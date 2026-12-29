//! The cases hold [`judge`] to `receipt_recorded.json`: each row names the judgments a case of the
//! script's self-test made, or one new judgment beside its control, each as steps over the passing
//! arguments, the stand-in judges' results, the calls the judges received and the outcome the
//! script's `judge` returned. Every judgment runs over the runbooks' scratch tree, whose root is the
//! context's root, with the stand-ins for Cargo and the lister. A recorded
//! receipt is compared as [`spoken`] words it. A case that builds a judgment of its own beside a row
//! states that judgment's outcome in its assertions.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::*;
use crate::gameday::package_digest;
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::measurement_frame::COMMIT;
use crate::measurement_frame::edits_support::{apply, string};
use crate::measurement_frame::test_support::{items, members};
use crate::python;
use crate::readiness::check::tests::{rows as check_rows, spoken, world};
use crate::readiness::inputs_support::{self, arranged, passing_context};
use crate::readiness::judges_support::{
    IMAGE, NONE_KEY, Rerunning, StandIn, doubting, neither, refusing,
};
use crate::readiness::record_support::CONTEXT;
use crate::readiness::runbooks::tests::{Planted, planted};
use crate::readiness::sources::tests::built;
use crate::readiness::{Cited, Context, confirmation, verdict_support};
use crate::text::Text;

const ROWS: &str = include_str!("receipt_recorded.json");
const CHECK: &str = include_str!("check_recorded.json");
const RUNBOOK_ROWS: &str = include_str!("runbooks_recorded.json");

/// The members of a judgment that a row writes as steps over the passing value or over the row's
/// previous judgment.
const STEPPED: [&str; 11] = [
    "record",
    "inputs",
    "committed",
    "results",
    "context.files",
    "context.acceptance",
    "context.acceptance_cited",
    "context.catalog",
    "context.fis",
    "context.gamedays",
    "receipt",
];

fn head_text<'a>(document: &'a Object, key: &str) -> Option<&'a Value> {
    match document.get("recorded") {
        Some(Value::Object(head)) => head.get(key),
        _ => None,
    }
}

/// `admitted` returns the rows file where [`verdict_support::admitted`] admits it over the inputs
/// file's rows and the recorded context, and its `recorded` member names the whole check's and the
/// runbooks' rows files each by its name, the SHA-256 of its bytes and the commit that file records.
/// `admitted` accepts for `judge_sha256` and for `tree_action_sha256` any text of 64 characters of
/// `0` to `9` and `a` to `f`.
fn admitted(rows: &str, check: &str, runbooks: &str) -> Result<Object, String> {
    let document = verdict_support::admitted(rows, inputs_support::ROWS, CONTEXT)?;
    for (name, file, text) in [
        ("check", "check_recorded.json", check),
        ("runbooks", "runbooks_recorded.json", runbooks),
    ] {
        let parsed = match json::parse_unique(text) {
            Ok(Value::Object(parsed)) => parsed,
            _ => return Err(format!("the {name} rows file is a JSON object")),
        };
        let digest = python::hexdigest(text.as_bytes());
        let commit = match head_text(&parsed, "commit") {
            Some(commit @ Value::String(found)) if COMMIT.fullmatch(found) => commit,
            _ => return Err(format!("the {name} rows file names no commit")),
        };
        for (key, expected) in [
            (name.to_owned(), Some(Value::String(Text::from(file)))),
            (
                format!("{name}_sha256"),
                Some(Value::String(Text::from(digest))),
            ),
            (format!("{name}_commit"), Some(commit.clone())),
        ] {
            if head_text(&document, &key) != expected.as_ref() {
                return Err(format!("the rows file names another {key}"));
            }
        }
    }
    for key in ["judge_sha256", "tree_action_sha256"] {
        let hex = |text: &Text| {
            text.to_str().is_some_and(|text| {
                text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
        };
        if !matches!(head_text(&document, key), Some(Value::String(found)) if hex(found)) {
            return Err(format!("the rows file names no {key}"));
        }
    }
    Ok(document)
}

static DOCUMENT: LazyLock<Object> =
    LazyLock::new(|| admitted(ROWS, CHECK, RUNBOOK_ROWS).unwrap_or_else(|why| panic!("{why}")));

fn member(name: &str) -> &'static Value {
    DOCUMENT
        .get(name)
        .unwrap_or_else(|| panic!("the rows file holds {name}"))
}

fn passing(name: &str) -> &'static Value {
    members(member("passing"))
        .get(name)
        .unwrap_or_else(|| panic!("the passing members hold {name}"))
}

fn rows() -> &'static [Value] {
    items(member("rows"))
}

fn row(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(members)
        .find(|row| {
            row.get("name")
                .map(string)
                .is_some_and(|found| *found == name)
        })
        .unwrap_or_else(|| panic!("no row is named {name}"))
}

fn texts(values: &[Text]) -> Value {
    Value::Array(values.iter().cloned().map(Value::String).collect())
}

fn text_list(value: &Value) -> Vec<Text> {
    items(value).iter().map(string).cloned().collect()
}

/// `context_value` writes the six members of `ctx` that a row's steps address, a file of `None` as
/// null and a present file as the text of its bytes.
fn context_value(ctx: &Context) -> Object {
    let mut files = Object::new();
    for (key, data) in &ctx.files {
        let text = data.as_ref().map_or(Value::Null, |data| {
            let text = std::str::from_utf8(data).expect("a pinned file is UTF-8");
            Value::String(Text::from(text))
        });
        files.insert(*key, text);
    }
    let listed = |texts: &std::collections::BTreeSet<Text>| {
        Value::Array(texts.iter().cloned().map(Value::String).collect())
    };
    let mut cited = Object::new();
    cited.insert("sources", listed(&ctx.acceptance_cited.sources));
    cited.insert("cited", listed(&ctx.acceptance_cited.ids));
    let mut found = Object::new();
    found.insert("context.files", Value::Object(files));
    found.insert("context.acceptance", ctx.acceptance.clone());
    found.insert("context.acceptance_cited", Value::Object(cited));
    found.insert("context.catalog", Value::Object(ctx.catalog.clone()));
    found.insert("context.fis", ctx.fis.clone());
    found.insert(
        "context.gamedays",
        ctx.gamedays.clone().unwrap_or(Value::Null),
    );
    found
}

/// `context_from` is the context whose six members `full` holds, with the pinned files' keys of
/// `keys` in their order and `root` as its root.
fn context_from(full: &Object, keys: &Context, root: &Path) -> Context {
    let at = |key: &str| {
        full.get(key)
            .unwrap_or_else(|| panic!("the judgment holds {key}"))
    };
    let files = members(at("context.files"));
    assert_eq!(
        files.len(),
        keys.files.len(),
        "the pinned files keep their keys"
    );
    let files = keys
        .files
        .iter()
        .map(|(key, _)| {
            let data = match files.get(key) {
                Some(Value::Null) => None,
                Some(Value::String(text)) => {
                    Some(text.to_str().expect("UTF-8").as_bytes().to_vec())
                }
                other => panic!("the pinned file {key} is a text or null, not {other:?}"),
            };
            (*key, data)
        })
        .collect();
    let cited = members(at("context.acceptance_cited"));
    let set = |key: &str| {
        text_list(cited.get(key).expect("the cited index"))
            .into_iter()
            .collect()
    };
    Context {
        files,
        acceptance: at("context.acceptance").clone(),
        acceptance_cited: Cited {
            sources: set("sources"),
            ids: set("cited"),
        },
        catalog: members(at("context.catalog")).clone(),
        fis: at("context.fis").clone(),
        gamedays: match at("context.gamedays") {
            Value::Null => None,
            gamedays => Some(gamedays.clone()),
        },
        packages: None,
        root: root.to_path_buf(),
    }
}

static WORLD: LazyLock<Committed> = LazyLock::new(|| {
    let rows = check_rows();
    let (_, committed) = world(&rows[0], Path::new("/nonexistent-receipt-root"));
    committed
});

static PASSING_CONTEXT: LazyLock<Context> =
    LazyLock::new(|| passing_context(Path::new("/nonexistent-receipt-root")));

fn committed_value(committed: &Committed) -> Value {
    let mut found = Object::new();
    found.insert("acceptance_gates", texts(&committed.acceptance_gates));
    found.insert("document", committed.document.clone());
    found.insert("hit_gate_open", texts(&committed.hit_gate_open));
    found.insert("quint_blocked", committed.quint_blocked.clone());
    found.insert("end_cases", Value::Array(committed.end_cases.clone()));
    Value::Object(found)
}

/// The passing value of each member of [`STEPPED`]: the inputs file's passing record, inputs and
/// context, the whole check's five further members with the rows file's passing steps, and the rows
/// file's passing results and receipt.
static BASES: LazyLock<Object> = LazyLock::new(|| {
    let (inputs, record, _, _) = arranged(&Value::Object(Object::new()));
    let mut committed = committed_value(&WORLD);
    apply(&mut committed, passing("committed"));
    let mut found = Object::new();
    found.insert("record", Value::Object(record));
    found.insert("inputs", inputs);
    found.insert("committed", committed);
    found.insert("results", passing("results").clone());
    for (key, value) in context_value(&PASSING_CONTEXT).into_members() {
        found.insert(key, value);
    }
    found.insert("receipt", passing("receipt").clone());
    found
});

/// `full` gives each member of [`STEPPED`] of `judgment`: its steps over the passing value, or over
/// the value of `previous` where the judgment lists the member under `over`. The receipt stands only
/// where the judgment's outcome is a receipt.
fn full(judgment: &Object, previous: Option<&Object>) -> Object {
    let steps = judgment.get("steps").map(members);
    let over = judgment.get("over").map(text_list).unwrap_or_default();
    let receipt = judgment
        .get("outcome")
        .is_some_and(|o| matches!(o, Value::String(word) if *word == "receipt"));
    let mut found = Object::new();
    for key in STEPPED {
        if key == "receipt" && !receipt {
            continue;
        }
        let mut value = if over.iter().any(|name| *name == key) {
            previous
                .and_then(|previous| previous.get(key))
                .expect("a previous judgment")
                .clone()
        } else {
            BASES.get(key).expect("a passing value").clone()
        };
        if let Some(steps) = steps.and_then(|steps| steps.get(key)) {
            apply(&mut value, steps);
        }
        found.insert(key, value);
    }
    found
}

fn pairs(value: &Value) -> Vec<(String, String)> {
    items(value)
        .iter()
        .map(|pair| {
            let pair = items(pair);
            (string(&pair[0]).to_string(), string(&pair[1]).to_string())
        })
        .collect()
}

/// `confirming` returns `confirmation` for `"confirmation"` and `neither` for `"neither"`. For an
/// object, it selects the first of `neither`, `doubting` and `refusing` whose output for two null inputs
/// matches `returns`.
fn confirming(name: &Value) -> Confirm {
    if let Value::String(name) = name {
        return match name.to_str() {
            Some("confirmation") => confirmation,
            Some("neither") => neither,
            other => panic!("no confirming function is named {other:?}"),
        };
    }
    let returns = members(name)
        .get("returns")
        .expect("a pair a function returns");
    let pair = |found: (Option<Object>, Option<Text>)| {
        let (refusal, doubt) = found;
        Value::Array(vec![
            refusal.map_or(Value::Null, Value::Object),
            doubt.map_or(Value::Null, Value::String),
        ])
    };
    let candidates: [Confirm; 3] = [neither, doubting, refusing];
    *candidates
        .iter()
        .find(|candidate| candidate(&Value::Null, &Value::Null).map(pair).as_ref() == Ok(returns))
        .unwrap_or_else(|| panic!("no confirming function returns {returns:?}"))
}

/// `lay` removes `docs` under the tree's root and creates each runbook file the judgment names.
fn lay(planted: &Planted, docs: &Object) {
    let at = planted.root.join("docs");
    match fs::symlink_metadata(&at) {
        Ok(_) => fs::remove_dir_all(&at).expect("the documents go"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", at.display()),
    }
    for (path, content) in docs.iter() {
        let path = path.to_str().expect("a document path is UTF-8");
        assert!(
            path.starts_with("docs/")
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
            "the document {path:?}"
        );
        let at = planted.root.join(path);
        fs::create_dir_all(at.parent().expect("a document has a directory")).expect("a directory");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&at)
            .expect("the document is created");
        let content = string(content).to_str().expect("a document is UTF-8");
        std::io::Write::write_all(&mut file, content.as_bytes()).expect("the document is written");
    }
}

fn replaced(value: Value, from: &Text, to: &Text) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(values) => {
            Value::Array(values.into_iter().map(|v| replaced(v, from, to)).collect())
        }
        Value::Object(object) => {
            let mut found = Object::new();
            for (key, value) in object.into_members() {
                found.insert(key, replaced(value, from, to));
            }
            Value::Object(found)
        }
        other => other,
    }
}

fn rooted(got: Result<Object, Refusal>, root: &Path) -> Result<Value, Refusal> {
    let root = Text::from(root.to_str().expect("the tree's root is UTF-8"));
    let shown = Text::from("<root>");
    match got {
        Ok(receipt) => Ok(replaced(Value::Object(receipt), &root, &shown)),
        Err(refusal) => {
            let sentence = refusal.sentence().replace(&root, &shown);
            Err(match refusal.kind() {
                Kind::Refused => Refusal::refused(sentence),
                Kind::Fault => Refusal::fault(sentence),
            })
        }
    }
}

fn ran(
    judgment: &Object,
    full: &Object,
    planted: &Planted,
    judges: &mut StandIn,
) -> Result<Value, Refusal> {
    let owning = members(judgment.get("owning").unwrap_or_else(|| passing("owning")));
    let mut reads: Vec<Object> = match judgment.get("again") {
        Some(reads) => items(reads)
            .iter()
            .map(|read| members(read).clone())
            .collect(),
        None => vec![owning.clone()],
    };
    reads.reverse();
    let got = ran_with(judgment, full, planted, judges, &mut || {
        Ok(reads.pop().expect("one second read of the owning judges"))
    });
    assert!(
        reads.is_empty(),
        "the library reads the owning judges' digests again"
    );
    got
}

fn ran_with(
    judgment: &Object,
    full: &Object,
    planted: &Planted,
    judges: &mut StandIn,
    again: &mut dyn FnMut() -> Result<Object, Refusal>,
) -> Result<Value, Refusal> {
    let docs = judgment.get("docs").unwrap_or_else(|| passing("docs"));
    lay(planted, members(docs));
    let record = full.get("record").expect("a record");
    let inputs = full.get("inputs").expect("inputs");
    let five = members(full.get("committed").expect("the five members"));
    let five = |key: &str| {
        five.get(key)
            .unwrap_or_else(|| panic!("the members hold {key}"))
    };
    let committed = Committed {
        context: context_from(full, &PASSING_CONTEXT, &planted.root),
        acceptance_gates: text_list(five("acceptance_gates")),
        document: five("document").clone(),
        hit_gate_open: text_list(five("hit_gate_open")),
        quint_blocked: five("quint_blocked").clone(),
        end_cases: items(five("end_cases")).to_vec(),
        acceptance_ctx: WORLD.acceptance_ctx.clone(),
        log: Value::Null,
    };
    let tables = members(judgment.get("tables").unwrap_or_else(|| passing("tables")));
    let table = |key: &str| pairs(tables.get(key).expect("a table"));
    let (deferred, owners) = (table("deferred"), table("owners"));
    let deferred: Vec<(&str, &str)> = deferred
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let owners: Vec<(&str, &str)> = owners
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let confirms: Vec<(String, Confirm)> = items(tables.get("confirms").expect("confirms"))
        .iter()
        .map(|pair| {
            let pair = items(pair);
            (string(&pair[0]).to_string(), confirming(&pair[1]))
        })
        .collect();
    let confirms: Vec<(&str, Confirm)> = confirms.iter().map(|(k, f)| (k.as_str(), *f)).collect();
    let owning = members(judgment.get("owning").unwrap_or_else(|| passing("owning"))).clone();
    let mut sources = built(&planted.root, &planted.tools);
    let judge_sha256 = string(head_text(&DOCUMENT, "judge_sha256").expect("a digest")).clone();
    let digest = |key: &str, passing: &str| {
        judgment
            .get(key)
            .map_or_else(|| Text::from(passing), |found| string(found).clone())
    };
    let (record_sha256, inputs_sha256) = (
        digest("record_sha256", &"a".repeat(64)),
        digest("inputs_sha256", &"b".repeat(64)),
    );
    let mut caller = Caller {
        judge_sha256: &judge_sha256,
        owning: &owning,
        again,
        sources: &mut sources,
        deferred: &deferred,
        owners: &owners,
        confirms: &confirms,
    };
    let got = judge(
        record,
        inputs,
        &committed,
        judges,
        &record_sha256,
        &inputs_sha256,
        &mut caller,
    );
    rooted(got, &planted.root)
}

/// For each result of `full` that holds `fault` and `sentence`, `faulted` rewrites the text
/// `refused: <fault>: <sentence>` within `receipt` to `refused: Fault: <sentence>`.
fn faulted(receipt: &Value, full: &Object) -> Value {
    let mut receipt = receipt.clone();
    for (_, result) in members(full.get("results").expect("results")).iter() {
        let result = members(result);
        if let (Some(class), Some(sentence)) = (result.get("fault"), result.get("sentence")) {
            let (class, sentence) = (string(class), string(sentence));
            let from = Text::from(format!("refused: {class}: {sentence}"));
            let to = Text::from(format!("refused: Fault: {sentence}"));
            receipt = replaced(receipt, &from, &to);
        }
    }
    receipt
}

/// A recorded receipt holds each open gate's reasons alone. `gated` gives each gate of `receipt`
/// the form `{owner, lifts_when, reasons}`, with the two members `record` holds for that gate.
fn gated(mut receipt: Value, record: &Value) -> Value {
    let Value::Object(members) = &mut receipt else {
        panic!("a recorded receipt is an object");
    };
    let gates = members
        .get_mut("gates")
        .expect("a recorded receipt holds gates");
    let mut formed = Object::new();
    for (name, reasons) in self::members(gates).iter() {
        let stated = at(
            record,
            &["gates", name.to_str().expect("a gate's name is UTF-8")],
        );
        let mut gate = Object::new();
        for key in ["owner", "lifts_when"] {
            gate.insert(key, at(stated, &[key]).clone());
        }
        gate.insert("reasons", reasons.clone());
        formed.insert(name.clone(), Value::Object(gate));
    }
    *gates = Value::Object(formed);
    receipt
}

/// `first_difference` names the first member path at which `got` and `expected` differ.
fn first_difference(got: &Value, expected: &Value, path: &str) -> Option<String> {
    match (got, expected) {
        (Value::Object(one), Value::Object(other)) => {
            let keys = |object: &Object| object.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
            if keys(one) != keys(other) {
                return Some(format!(
                    "{path}: keys {:?} against {:?}",
                    keys(one),
                    keys(other)
                ));
            }
            one.iter().find_map(|(key, value)| {
                first_difference(value, other.get_text(key)?, &format!("{path}/{key}"))
            })
        }
        (Value::Array(one), Value::Array(other)) if one.len() == other.len() => one
            .iter()
            .zip(other)
            .enumerate()
            .find_map(|(at, (a, b))| first_difference(a, b, &format!("{path}/{at}"))),
        _ if json::line(got) == json::line(expected) => None,
        _ => Some(format!(
            "{path}: {} against {}",
            json::line(got),
            json::line(expected)
        )),
    }
}

fn outcome_holds(name: &str, got: &Result<Value, Refusal>, judgment: &Object, full: &Object) {
    let outcome = judgment.get("outcome").expect("an outcome");
    match (outcome, got) {
        (Value::String(word), Ok(receipt)) if *word == "receipt" => {
            let record = full.get("record").expect("a record");
            let expected = gated(
                spoken(&faulted(full.get("receipt").expect("a receipt"), full)),
                record,
            );
            if let Some(at) = first_difference(receipt, &expected, "") {
                panic!("{name}: the receipt differs at {at}");
            }
        }
        (Value::Object(outcome), Err(refusal)) if outcome.get("refusal").is_some() => {
            let sentence = string(
                outcome
                    .get("library")
                    .or(outcome.get("refusal"))
                    .expect("a sentence"),
            );
            assert_eq!(
                (refusal.kind(), refusal.sentence()),
                (Kind::Refused, sentence),
                "{name}"
            );
        }
        (Value::Object(outcome), Err(refusal)) if outcome.get("fault").is_some() => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal:?}");
        }
        (outcome, got) => panic!("{name}: the script gives {outcome:?}, the library {got:?}"),
    }
}

/// The judgments whose recorded outcome is a receipt and which the tool refuses, each row with its
/// judgments' places from 1 and the tool's sentence, worked by hand from the row: the judgment
/// supplies a rehearsal record that its judge cannot read, one of another digest than its index
/// entry records, or one for an entry that records no rehearsal.
const DEPARTS: [(&str, &[usize], &str); 5] = [
    (
        EDITED_ROW,
        &[2],
        "the rehearsal record supplied for runbook RB-hold-device has the SHA-256 \
         eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee, and the entry's rehearsal \
         records dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
    ),
    (
        EDITED_ROW,
        &[4, 5, 20],
        "the rehearsal record supplied for runbook RB-hold-device does not read: rehearsal record \
         'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd' is unreadable",
    ),
    (
        EDITED_ROW,
        &[11, 13, 14],
        "malformed inputs file: runbooks name rehearsal records for ['RB-hold-device'], whose \
         index entries record no rehearsal",
    ),
    (
        "the rehearsal judge refuses",
        &[1],
        "the rehearsal record supplied for runbook RB-hold-device does not read: the rehearsal \
         judge refuses rehearsal",
    ),
    (
        "the rehearsal judge faults",
        &[1],
        "the rehearsal record supplied for runbook RB-hold-device does not read: the rehearsal \
         judge cannot read rehearsal",
    ),
];
const EDITED_ROW: &str = "test_a_runbook_edited_after_verification_grades_its_item_stale";

/// `replayed` runs each judgment of `row` in order over `planted`, holds its calls and its outcome
/// to the recorded ones, or its outcome to the sentence [`DEPARTS`] holds for it, and returns the
/// library's outcomes. A judgment of [`DEPARTS`] that the inputs check refuses calls no judge.
fn replayed(row: &Object, planted: &Planted) -> Vec<Result<Value, Refusal>> {
    let name = string(row.get("name").expect("a name")).to_string();
    let mut previous: Option<Object> = None;
    let mut outcomes = Vec::new();
    for (at, judgment) in items(row.get("judgments").expect("judgments"))
        .iter()
        .enumerate()
    {
        let judgment = members(judgment);
        let full = full(judgment, previous.as_ref());
        let mut judges = StandIn::new(members(full.get("results").expect("results")).clone());
        let label = format!("{name}: judgment {}", at + 1);
        let departs = DEPARTS
            .iter()
            .find(|(row, places, _)| *row == name && places.contains(&(at + 1)));
        let got = match departs {
            Some(_) => ran_with(judgment, &full, planted, &mut judges, &mut || {
                panic!("{label}: a refused judgment reads the owning judges' digests once")
            }),
            None => ran(judgment, &full, planted, &mut judges),
        };
        let called = match departs {
            Some((.., sentence)) if sentence.starts_with("malformed inputs file") => &[][..],
            _ => items(judgment.get("calls").expect("calls")),
        };
        assert_eq!(judges.calls(), called, "{label}: the calls");
        match departs {
            Some((.., sentence)) => {
                let refused = Refusal::refused(Text::from(*sentence));
                assert_eq!(got, Err(refused), "{label}");
            }
            None => outcome_holds(&label, &got, judgment, &full),
        }
        outcomes.push(got);
        previous = Some(full);
    }
    outcomes
}

fn case(name: &str) -> Vec<Result<Value, Refusal>> {
    let planted = planted();
    replayed(row(&format!("test_{name}")), &planted)
}

fn receipt(outcome: &Result<Value, Refusal>) -> &Object {
    match outcome {
        Ok(receipt) => members(receipt),
        Err(refusal) => panic!("a receipt, not {refusal:?}"),
    }
}

fn at<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |value, key| {
        members(value)
            .get(key)
            .unwrap_or_else(|| panic!("{path:?} reaches {key}"))
    })
}

fn word(text: &str) -> Value {
    Value::String(Text::from(text))
}

#[test]
fn every_row_gives_the_script_s_outcome() {
    let planted = planted();
    assert_eq!(rows().len(), 124);
    assert_eq!(
        rows()
            .iter()
            .filter(|r| members(r).get("line").is_some())
            .count(),
        59
    );
    for row in rows() {
        replayed(members(row), &planted);
    }
}

fn grade<'a>(receipt: &'a Object, item: &str) -> &'a Value {
    at(receipt.get("items").expect("items"), &[item, "grade"])
}

fn ids_of(record: &Object, keep: impl Fn(&Object) -> bool) -> Vec<Value> {
    items(record.get("items").expect("items"))
        .iter()
        .map(members)
        .filter(|item| keep(item))
        .map(|item| item.get("id").expect("an id").clone())
        .collect()
}

#[test]
fn no_evidence_grades_every_applicable_item_missing_and_reads_not_ready() {
    let outcomes = case("no_evidence_grades_every_applicable_item_missing_and_reads_not_ready");
    let receipt = receipt(&outcomes[0]);
    let base = crate::readiness::record_support::record();
    let applicable = ids_of(&base, |i| {
        i.get("applicability") == Some(&word("applicable"))
    });
    assert!(!applicable.is_empty());
    for id in &applicable {
        assert_eq!(
            grade(receipt, string(id).to_str().expect("an id")),
            &word("MISSING")
        );
    }
    assert_eq!(receipt.get("recommended_verdict"), Some(&word("NOT READY")));
    assert_eq!(receipt.get("ready"), Some(&Value::Bool(false)));
    let gates: Vec<_> = members(receipt.get("gates").expect("gates"))
        .iter()
        .map(|(k, _)| k.clone())
        .collect();
    let committed: Vec<_> = members(base.get("gates").expect("gates"))
        .iter()
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(gates, committed);
    assert_eq!(
        receipt.get("contradicted"),
        Some(&Value::Object(Object::new()))
    );
    let dependencies = ids_of(&base, |i| i.get("domain") == Some(&word("dependencies")));
    assert_eq!(
        at(
            &Value::Object(receipt.clone()),
            &["domains", "dependencies"]
        ),
        &Value::Array(dependencies)
    );
}

/// The row's record holds `attach-slots` unlifted and its report gives that gate no reason. An
/// implementation that prints the reasons alone, as the script did, or that leaves a gate with no
/// reason out of the map, fails the first comparison, whose members are copied by hand from the
/// passing record.
#[test]
fn an_open_gate_reads_its_owner_its_lifting_condition_and_its_reasons() {
    let outcomes = case("no_evidence_grades_every_applicable_item_missing_and_reads_not_ready");
    let gates = receipt(&outcomes[0]).get("gates").expect("gates");
    let unreasoned = json::parse(concat!(
        r#"{"owner": "attach-slot-reclamation", "lifts_when": "a volume takes a fourth and later "#,
        r#"attachment after earlier ones ended, through production code, and an ended attachment "#,
        r#"passes no enrollment, designation, takeover or restart check and retires nothing", "#,
        r#""reasons": []}"#,
    ));
    assert_eq!(at(gates, &["attach-slots"]), &unreasoned.expect("JSON"));
    let runbooks = members(at(gates, &["runbooks"]));
    assert_eq!(runbooks.get("owner"), Some(&word("failover-rehearsals")));
    let reasons = items(runbooks.get("reasons").expect("reasons"));
    assert_eq!(
        reasons.first(),
        Some(&word("the runbook index holds no entry"))
    );
    assert_eq!((runbooks.len(), reasons.len()), (3, 3));
}

#[test]
fn every_item_passing_with_gates_open_is_not_ready_and_names_them() {
    let outcomes = case("every_item_passing_with_gates_open_is_not_ready_and_names_them");
    let receipt = receipt(&outcomes[0]);
    let items = members(receipt.get("items").expect("items"));
    let grades: std::collections::BTreeSet<_> = items
        .iter()
        .map(|(_, item)| string(members(item).get("grade").expect("a grade")).clone())
        .collect();
    let expected = [Text::from("NOT APPLICABLE"), Text::from("VERIFIED")];
    assert_eq!(grades.into_iter().collect::<Vec<_>>(), expected);
    assert_eq!(receipt.get("recommended_verdict"), Some(&word("READY")));
    assert_eq!(receipt.get("ready"), Some(&Value::Bool(false)));
    assert!(
        members(receipt.get("gates").expect("gates"))
            .get("gamedays")
            .is_some()
    );
    for (id, item) in items.iter() {
        let item = members(item);
        if item.get("source") == Some(&word("review"))
            && item.get("grade") == Some(&word("VERIFIED"))
        {
            let graded = item.get("reviewer_graded").is_some_and(python::truthy);
            assert!(graded, "{id:?}");
        }
    }
}

#[test]
fn a_failed_injection_with_a_green_service_grades_missing() {
    let outcomes = case("a_failed_injection_with_a_green_service_grades_missing");
    let receipt = receipt(&outcomes[0]);
    assert_eq!(
        grade(receipt, "host-loss-multi-shard-staging"),
        &word("MISSING")
    );
    assert_eq!(grade(receipt, "fis-pause"), &word("MISSING"));
    assert_eq!(receipt.get("recommended_verdict"), Some(&word("NOT READY")));
}

#[test]
fn a_tabletop_result_offered_for_a_staging_item_is_refused() {
    let outcomes = case("a_tabletop_result_offered_for_a_staging_item_is_refused");
    let receipt = receipt(&outcomes[0]);
    assert_eq!(grade(receipt, "census-full-staging"), &word("MISSING"));
    assert_eq!(grade(receipt, "unknown-write-tabletop"), &word("VERIFIED"));
    let whole = Value::Object(receipt.clone());
    let refused = items(at(&whole, &["evidence", "gamedays", "GD-11", "refused"]));
    let opening = Text::from("objective census-full-staging names an item GD-11 does not grade");
    assert!(string(&refused[0]).starts_with(&opening), "{refused:?}");
}

fn parsed(text: &str) -> Value {
    json::parse(text).expect("a JSON text")
}

#[test]
fn the_receipt_names_every_input_and_reads_as_a_recommendation() {
    let outcomes = case("the_receipt_names_every_input_and_reads_as_a_recommendation");
    let whole = Value::Object(receipt(&outcomes[0]).clone());
    let member = |path: &[&str]| at(&whole, path).clone();
    assert_eq!(member(&["record_sha256"]), word(&"a".repeat(64)));
    assert_eq!(member(&["inputs_sha256"]), word(&"b".repeat(64)));
    assert_eq!(
        &member(&["judge_sha256"]),
        head_text(&DOCUMENT, "judge_sha256").expect("a digest")
    );
    assert_eq!(
        &member(&["pins"]),
        at(BASES.get("record").expect("a record"), &["pins"])
    );
    assert_eq!(
        member(&["envelope"]),
        parsed(r#"{"version": 1, "section": "readiness"}"#)
    );
    assert_eq!(member(&["revision"]), word(&"c".repeat(40)));
    assert_eq!(member(&["date"]), word("2026-11-21"));
    let mut owning = members(passing("owning")).clone();
    assert_eq!(owning.len(), 9);
    owning.insert("gameday-judge", Value::Null);
    assert_eq!(member(&["owning_judges_sha256"]), Value::Object(owning));
    let identity = format!(
        r#"{{"reviewer": "reviewer-a", "date": "2026-11-20", "artifact_sha256": "{}", "revision": "{}"}}"#,
        "7".repeat(64),
        "c".repeat(40)
    );
    assert_eq!(
        member(&["items", "support-model", "identity"]),
        parsed(&identity)
    );
    let hit = format!(
        r#"{{"campaign_sha256": "{}", "receipt_sha256": "{}"}}"#,
        "5".repeat(64),
        "a".repeat(64)
    );
    assert_eq!(member(&["evidence", "hit_gate"]), parsed(&hit));
    let record_digest = member(&["evidence", "gamedays", "GD-1", "identity", "record_sha256"]);
    assert_eq!(record_digest, word(&"8".repeat(64)));
    let lanes = format!(
        r#"{{"[\"workspace\", null]": {{"receipt_sha256": "{}", "judge_sha256": "{}", "revision": "{}"}}}}"#,
        "3".repeat(64),
        "4".repeat(64),
        "c".repeat(40)
    );
    assert_eq!(member(&["evidence", "lanes"]), parsed(&lanes));
    let fis = format!(
        r#"{{"episode_sha256": "{}", "lane_sha256": "{}"}}"#,
        "6".repeat(64),
        "f".repeat(64)
    );
    assert_eq!(member(&["evidence", "fis", "fis-pause"]), parsed(&fis));
    let acceptance = format!(
        r#"{{"inputs_sha256": "{}", "receipt_sha256": "{}", "accepted": true, "evidence": {{"lanes": {{"lane": "{}"}}}}}}"#,
        "1".repeat(64),
        "2".repeat(64),
        "3".repeat(64)
    );
    assert_eq!(member(&["evidence", "acceptance"]), parsed(&acceptance));
    let empty = canonical(&Value::Array(Vec::new()));
    assert_eq!(member(&["exception_register_sha256"]), word(&empty));
    let authorization = string(at(&whole, &["authorization"]));
    assert!(authorization.contains(&Text::from("a named human authorizes each wave")));
}

#[test]
fn a_refused_input_names_the_digest_of_the_bytes_it_refused() {
    let name = "test_a_refused_input_names_the_digest_of_the_bytes_it_refused";
    let outcomes = replayed(row(name), &planted());
    assert_eq!(outcomes.len(), 3);
    let mut previous = None;
    let mut paths = Vec::new();
    for judgment in items(row(name).get("judgments").expect("judgments")) {
        let full = full(members(judgment), previous.as_ref());
        let inputs = full.get("inputs").expect("inputs");
        let entry = members(&items(at(inputs, &["gamedays"]))[8]);
        assert_eq!(entry.get("id"), Some(&word("GD-9")));
        paths.push(string(entry.get("record").expect("a record path")).clone());
        previous = Some(full);
    }
    let digests = [python::hexdigest(b"[]"), python::hexdigest(b"null")];
    for (outcome, (path, digest)) in
        outcomes.iter().zip(
            paths
                .iter()
                .zip([Some(&digests[0]), Some(&digests[1]), None]),
        )
    {
        let whole = Value::Object(receipt(outcome).clone());
        assert_eq!(
            at(&whole, &["items", "census-full-staging", "grade"]),
            &word("UNVERIFIED")
        );
        let mut read = Object::new();
        if let Some(digest) = digest {
            read.insert(path.clone(), word(digest));
        }
        let read = Value::Object(read);
        assert_eq!(
            at(
                &whole,
                &["evidence", "gamedays", "GD-9", "identity", "read"]
            ),
            &read
        );
    }
    let whole = Value::Object(receipt(&outcomes[0]).clone());
    let mut identity = Object::new();
    identity.insert(
        "read",
        at(
            &whole,
            &["evidence", "gamedays", "GD-9", "identity", "read"],
        )
        .clone(),
    );
    assert_eq!(
        at(&whole, &["items", "census-full-staging", "identity"]),
        &Value::Object(identity)
    );
}

fn summary(receipt: &Object, keys: &[&str]) -> Vec<Value> {
    keys.iter()
        .map(|key| {
            receipt
                .get(key)
                .unwrap_or_else(|| panic!("the receipt holds {key}"))
                .clone()
        })
        .collect()
}

fn empty() -> Value {
    Value::Object(Object::new())
}

#[test]
fn all_gates_lifted_and_every_item_passing_reads_ready() {
    let outcomes = case("all_gates_lifted_and_every_item_passing_reads_ready");
    assert_eq!(outcomes.len(), 3);
    let keys = ["recommended_verdict", "ready", "gates", "contradicted"];
    let expected = vec![word("READY"), Value::Bool(true), empty(), empty()];
    assert_eq!(summary(receipt(&outcomes[0]), &keys), expected);
    let domains = members(receipt(&outcomes[0]).get("domains").expect("domains"));
    let names: Vec<&Text> = domains.iter().map(|(name, _)| name).collect();
    assert_eq!(names, DOMAINS.map(Text::from).iter().collect::<Vec<_>>());
    assert!(domains.iter().all(|(_, open)| items(open).is_empty()));
    let second = receipt(&outcomes[1]);
    let gates: Vec<_> = members(second.get("gates").expect("gates"))
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    assert_eq!(
        (second.get("ready"), gates),
        (Some(&Value::Bool(false)), vec![Text::from("budgets")])
    );
    let third = receipt(&outcomes[2]);
    let contradicted = members(third.get("contradicted").expect("contradicted"));
    assert!(contradicted.get("gamedays").is_some());
    assert_eq!(grade(third, "census-full-staging"), &word("FAILED"));
}

#[test]
fn a_refused_run_record_grades_unverified_and_the_receipt_is_written() {
    let outcomes = case("a_refused_run_record_grades_unverified_and_the_receipt_is_written");
    let first = Value::Object(receipt(&outcomes[0]).clone());
    assert_eq!(
        at(&first, &["items", "census-full-staging", "grade"]),
        &word("UNVERIFIED")
    );
    let refused = string(at(
        &first,
        &["evidence", "gamedays", "GD-9", "identity", "refused"],
    ));
    assert!(refused.starts_with(&Text::from("refused")), "{refused:?}");
    assert_eq!(outcomes.len(), 1);
}

#[test]
fn objectives_off_their_shape_grade_unverified_and_list_no_refusal() {
    let outcomes = case("objectives_off_their_shape_grade_unverified_and_list_no_refusal");
    assert_eq!(outcomes.len(), 3);
    for outcome in &outcomes {
        let whole = Value::Object(receipt(outcome).clone());
        assert_eq!(
            at(&whole, &["items", "wave-halt", "grade"]),
            &word("UNVERIFIED")
        );
        assert_eq!(
            at(&whole, &["evidence", "gamedays", "GD-12", "refused"]),
            &Value::Array(Vec::new())
        );
    }
}

#[test]
fn a_contradicted_lift_or_an_accepted_exception_alone_keeps_ready_false() {
    let outcomes = case("a_contradicted_lift_or_an_accepted_exception_alone_keeps_ready_false");
    let keys = ["recommended_verdict", "gates", "contradicted", "ready"];
    let expected = vec![
        word("READY WITH EXPLICIT EXCEPTIONS"),
        empty(),
        empty(),
        Value::Bool(false),
    ];
    assert_eq!(summary(receipt(&outcomes[0]), &keys), expected);
    assert_eq!(
        receipt(&outcomes[0]).get("valid_until"),
        Some(&word("2026-12-20"))
    );
    assert_eq!(
        receipt(&outcomes[1]).get("valid_until"),
        Some(&word("2026-12-01"))
    );
    let third = receipt(&outcomes[2]);
    let named: Vec<_> = members(third.get("contradicted").expect("contradicted"))
        .iter()
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(named, [Text::from("acceptance")]);
    let keys = ["recommended_verdict", "gates", "ready"];
    assert_eq!(
        summary(third, &keys),
        vec![word("READY"), empty(), Value::Bool(false)]
    );
}

#[test]
fn owning_judges_that_change_during_a_run_refuse_the_receipt() {
    let outcomes = case("owning_judges_that_change_during_a_run_refuse_the_receipt");
    let Err(refusal) = &outcomes[0] else {
        panic!("the receipt is refused");
    };
    let sentence = Text::from("owning judges ['hardware-lane.py'] changed while the judge ran");
    assert_eq!(
        (refusal.kind(), refusal.sentence()),
        (Kind::Refused, &sentence)
    );
}

#[test]
fn a_run_record_judged_without_a_catalog_lists_its_objectives_refused() {
    let outcomes = case("a_run_record_judged_without_a_catalog_lists_its_objectives_refused");
    let first = Value::Object(receipt(&outcomes[0]).clone());
    assert_eq!(
        items(at(&first, &["evidence", "gamedays", "GD-12", "refused"])).len(),
        1
    );
    assert_eq!(
        at(&first, &["items", "wave-halt", "grade"]),
        &word("MISSING")
    );
    assert_eq!(outcomes.len(), 1);
}

#[test]
fn a_null_lane_passes_the_inputs_check_only_for_a_failed_injection() {
    let outcomes = case("a_null_lane_passes_the_inputs_check_only_for_a_failed_injection");
    assert_eq!(grade(receipt(&outcomes[0]), "fis-pause"), &word("MISSING"));
}

const PASSING_ROW: &str = "the passing arguments under judges that record a digest of each key";

fn shown_calls(calls: &[Value]) -> Vec<String> {
    calls
        .iter()
        .map(|call| {
            let call = items(call);
            format!(
                "{} {}",
                string(&call[0]),
                json::line(call.last().expect("an argument"))
            )
        })
        .collect()
}

fn calls_of(name: &str) -> Vec<String> {
    let judgment = judgment_of(name);
    let full = full(judgment, None);
    let mut judges = StandIn::new(members(full.get("results").expect("results")).clone());
    let got = ran(judgment, &full, &planted(), &mut judges);
    outcome_holds(name, &got, judgment, &full);
    shown_calls(judges.calls())
}

#[test]
fn the_judges_are_called_in_the_order_of_the_receipt_s_evidence() {
    let mut expected: Vec<String> = [
        "lane \"cccccccccccccccccccccccccccccccccccccccc\"",
        "acceptance \"acc\"",
        "hit_gate \"hit\"",
        "fis \"cccccccccccccccccccccccccccccccccccccccc\"",
    ]
    .map(str::to_owned)
    .to_vec();
    let mut gamedays = Vec::new();
    for package in 1..=14 {
        gamedays.push(vec![format!("gameday \"gd-GD-{package}\"")]);
        if package == 2 {
            gamedays[1].push("rerun \"ev-GD-2\"".to_owned());
        }
    }
    let mut passing = expected.clone();
    passing.extend(gamedays.iter().flatten().cloned());
    assert_eq!(calls_of(PASSING_ROW), passing);
    let mut rehearsed = passing.clone();
    rehearsed.push("rehearsal \"rehearsal\"".to_owned());
    assert_eq!(calls_of("a rehearsal judged"), rehearsed);
    expected.extend(gamedays.iter().rev().flatten().cloned());
    assert_eq!(calls_of("the game-day entries in reverse order"), expected);
    assert_ne!(expected, passing);
}

fn missing_of(receipt: &Value) -> &Value {
    at(receipt, &["evidence", "gamedays", "GD-9", "identity"])
}

/// Each call of a judge follows a call of `forget`, so the `read` of a refused call names the
/// digest of that call's key alone; under judges whose `forget` keeps what earlier calls read, the
/// same refusal names every key read before it.
#[test]
fn a_refusal_names_the_digests_of_its_own_call_alone() {
    let judgment = judgment_of("the gameday judge refuses");
    let full = full(judgment, None);
    let results = members(full.get("results").expect("results")).clone();
    let planted = planted();
    let forgetting = ran(
        judgment,
        &full,
        &planted,
        &mut StandIn::new(results.clone()),
    );
    let keeping = ran(
        judgment,
        &full,
        &planted,
        &mut StandIn::unforgetting(results),
    );
    let read = |outcome: &Result<Value, Refusal>| {
        let receipt = outcome.as_ref().expect("a receipt");
        members(at(missing_of(receipt), &["read"]))
            .iter()
            .map(|(key, _)| key.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(read(&forgetting), ["gd-GD-9"]);
    let mut earlier: Vec<String> = ["lane", "acc", "hit", "fis"].map(str::to_owned).to_vec();
    for package in 1..=8 {
        earlier.push(format!("gd-GD-{package}"));
        if package == 2 {
            earlier.push("ev-GD-2".to_owned());
        }
    }
    earlier.push("gd-GD-9".to_owned());
    assert_eq!(read(&keeping), earlier);
}

#[test]
fn a_judge_s_fault_is_worded_fault() {
    let planted = planted();
    let refused = |name: &str| {
        let outcomes = replayed(row(name), &planted);
        string(at(
            missing_of(outcomes[0].as_ref().expect("a receipt")),
            &["refused"],
        ))
        .to_string()
    };
    assert_eq!(
        refused("the gameday judge faults"),
        "refused: Fault: the gameday judge cannot read gd-GD-9"
    );
    assert_eq!(
        refused("the gameday judge refuses"),
        "refused: Refusal: the gameday judge refuses gd-GD-9"
    );
}

const CALLS: [(&str, &str, &[&str]); 7] = [
    (
        "lane",
        "lane",
        &["evidence", "lanes", "[\"workspace\", null]"],
    ),
    ("acceptance", "acc", &["evidence", "acceptance"]),
    ("hit_gate", "hit", &["evidence", "hit_gate"]),
    ("fis", "fis", &["evidence", "fis", "fis-pause"]),
    (
        "gameday",
        "gd-GD-9",
        &["evidence", "gamedays", "GD-9", "identity"],
    ),
    (
        "rerun",
        "ev-GD-2",
        &["evidence", "gamedays", "GD-2", "rerun"],
    ),
    (
        "rehearsal",
        "rehearsal",
        &["items", "runbook-coverage", "reason"],
    ),
];

#[test]
fn a_refusal_and_a_fault_of_each_call_become_missing_with_that_call_s_digest() {
    let planted = planted();
    for (call, key, path) in CALLS {
        for (form, kind, sentence) in [
            ("refuses", "Refusal", "refuses"),
            ("faults", "Fault", "cannot read"),
        ] {
            let name = format!("the {call} judge {form}");
            let outcomes = replayed(row(&name), &planted);
            if call == "rehearsal" {
                assert!(outcomes[0].is_err(), "{name}: DEPARTS holds its sentence");
                continue;
            }
            let shown = at(outcomes[0].as_ref().expect("a receipt"), path);
            let missing = format!("refused: {kind}: the {call} judge {sentence} {key}");
            let mut read = Object::new();
            read.insert(key, word(&python::hexdigest(key.as_bytes())));
            let mut expected = Object::new();
            expected.insert("refused", word(&missing));
            expected.insert("read", Value::Object(read));
            assert_eq!(shown, &Value::Object(expected), "{name}");
        }
    }
}

#[test]
fn each_new_row_gives_another_outcome_than_its_control() {
    let planted = planted();
    let mut lines = std::collections::BTreeMap::new();
    let mut line = |row: &Object| -> String {
        let name = string(row.get("name").expect("a name")).to_string();
        lines
            .entry(name)
            .or_insert_with(|| outcome_line(&replayed(row, &planted)[0]))
            .clone()
    };
    let mut controlled = 0;
    for each in rows().iter().map(members) {
        let Some(control) = each.get("control") else {
            continue;
        };
        let control = row(string(control).to_str().expect("a name"));
        assert_ne!(line(each), line(control), "{:?}", each.get("name"));
        let differing = differing_inputs(&arguments(each), &arguments(control));
        assert!(
            one_input(&differing),
            "{:?} differs from its control in {differing:?}",
            each.get("name")
        );
        controlled += 1;
    }
    assert_eq!(controlled, 60);
}

fn names_of_either<'a>(one: &'a Object, two: &'a Object) -> Vec<&'a Text> {
    let mut names: Vec<&Text> = one.iter().map(|(name, _)| name).collect();
    names.extend(
        two.iter()
            .map(|(name, _)| name)
            .filter(|name| one.get_text(name).is_none()),
    );
    names
}

fn shared_names_reordered(one: &Object, two: &Object) -> bool {
    let shared = |object: &Object, other: &Object| {
        let names = object.iter().map(|(name, _)| name.clone());
        names
            .filter(|name| other.get_text(name).is_some())
            .collect::<Vec<_>>()
    };
    shared(one, two) != shared(two, one)
}

/// One difference between the arguments of two judgments.
#[derive(Debug, PartialEq)]
enum Differing {
    /// The pin of this name under `record.pins`.
    Pin(Text),
    /// The pinned file of this name under `context.files`.
    File(Text),
    /// Any other argument, by its path.
    Other(String),
}

fn labels(differing: &[Differing]) -> Vec<String> {
    differing
        .iter()
        .map(|each| match each {
            Differing::Pin(name) => format!("record.pins.{name}"),
            Differing::File(name) => format!("context.files.{name}"),
            Differing::Other(path) => path.clone(),
        })
        .collect()
}

const BY_MEMBER: [&str; 6] = [
    "record",
    "inputs",
    "results",
    "context.files",
    "tables",
    "committed",
];

fn without_read(result: &Value) -> String {
    let mut result = result.clone();
    if let Value::Object(result) = &mut result {
        result.remove("read");
    }
    json::line(&result)
}

/// `differing_inputs` names each difference between the arguments of two judgments. Where both
/// sides hold an object under a key of [`BY_MEMBER`], each differing member is named `key.name`,
/// a differing pinned file is [`Differing::File`], and each differing pin of two `record.pins`
/// objects is [`Differing::Pin`]. Every other difference takes the name of its key or member, so
/// a table whose pairs changed is one name. A member that one side lacks differs from every
/// value the other side holds for it, null included. Under `record`, `inputs` and `record.pins`,
/// shared names in another order are one difference under the object's name.
///
/// A result's `read` follows the order of the calls and stays out of the comparison. A result
/// that one side lacks counts where that side's `called` lists its key, since that side's call
/// was answered with no result. A second read `again` of `[]` is one the judgment did not reach
/// and stays out of the comparison, and so does `called` itself.
fn differing_inputs(mine: &Object, theirs: &Object) -> Vec<Differing> {
    let mut found = Vec::new();
    let line = |value: Option<&Value>| value.map(json::line);
    let unreached = |value: Option<&Value>| value == Some(&Value::Array(Vec::new()));
    let called = |side: &Object, key: &Text| {
        side.get("called")
            .is_some_and(|calls| items(calls).iter().any(|call| string(call) == key))
    };
    for key in names_of_either(mine, theirs) {
        if *key == "called" {
            continue;
        }
        let (value, other) = (mine.get_text(key), theirs.get_text(key));
        let by_member = BY_MEMBER.iter().any(|name| *key == *name);
        let (Some(Value::Object(one)), Some(Value::Object(two)), true) = (value, other, by_member)
        else {
            let skipped = *key == "again" && (unreached(value) || unreached(other));
            if !skipped && line(value) != line(other) {
                found.push(Differing::Other(key.to_string()));
            }
            continue;
        };
        let ordered = ["record", "inputs"].iter().any(|name| *key == *name);
        if ordered && shared_names_reordered(one, two) {
            found.push(Differing::Other(key.to_string()));
        }
        for name in names_of_either(one, two) {
            let (a, b) = (one.get_text(name), two.get_text(name));
            let path = format!("{key}.{name}");
            if *key == "results" {
                let differs = match (a, b) {
                    (Some(a), Some(b)) => without_read(a) != without_read(b),
                    (Some(_), None) => called(theirs, name),
                    (None, Some(_)) => called(mine, name),
                    (None, None) => false,
                };
                if differs {
                    found.push(Differing::Other(path));
                }
            } else if *key == "context.files" {
                if line(a) != line(b) {
                    found.push(Differing::File(name.clone()));
                }
            } else if *key == "record"
                && *name == "pins"
                && let (Some(Value::Object(a)), Some(Value::Object(b))) = (a, b)
            {
                if shared_names_reordered(a, b) {
                    found.push(Differing::Other(path));
                }
                for pin in names_of_either(a, b) {
                    if line(a.get_text(pin)) != line(b.get_text(pin)) {
                        found.push(Differing::Pin(pin.clone()));
                    }
                }
            } else if line(a) != line(b) {
                found.push(Differing::Other(path));
            }
        }
    }
    found
}

/// A pinned file changes with its pin in the record, so [`Differing::Pin`] and
/// [`Differing::File`] of one name count as one input. Every other pair of differences is two
/// inputs.
fn one_input(differing: &[Differing]) -> bool {
    match differing {
        [_] => true,
        [Differing::Pin(pin), Differing::File(file)]
        | [Differing::File(file), Differing::Pin(pin)] => pin == file,
        _ => false,
    }
}

#[test]
fn the_one_input_check_counts_two_changed_members_as_two() {
    let base = parsed(
        r#"{"inputs": {"a": 1, "b": 2}, "results": {"x": {"value": 1, "read": {"k": "1"}}, "y": {"value": 2}}, "again": []}"#,
    );
    let base = members(&base);
    let changed = |text: &str| differing_inputs(members(&parsed(text)), base);
    let one = changed(
        r#"{"inputs": {"a": 1, "b": 3}, "results": {"x": {"value": 1, "read": {"j": "2"}}}, "again": [{}]}"#,
    );
    assert_eq!(labels(&one), ["inputs.b"]);
    assert!(one_input(&one));
    let two_inputs = changed(
        r#"{"inputs": {"a": 0, "b": 3}, "results": {"x": {"value": 1}, "y": {"value": 2}}, "again": []}"#,
    );
    assert!(!one_input(&two_inputs), "{two_inputs:?}");
    let two_results = changed(
        r#"{"inputs": {"a": 1, "b": 2}, "results": {"x": {"value": 0}, "y": {"value": 0}}, "again": []}"#,
    );
    assert!(!one_input(&two_results), "{two_results:?}");
}

fn differing_between(mine: &str, theirs: &str) -> Vec<Differing> {
    differing_inputs(members(&parsed(mine)), members(&parsed(theirs)))
}

/// A member that one side lacks and the other holds as null is a differing input, under `inputs`
/// and among the arguments' own keys, whichever side lacks it: alone it is the one input, and
/// beside one changed member it makes two.
#[test]
fn the_one_input_check_tells_an_absent_member_from_a_null() {
    let base = r#"{"inputs": {"a": 1, "b": 2}, "docs": null}"#;
    let alone = r#"{"inputs": {"a": 1, "b": 2, "c": null}, "docs": null}"#;
    assert_eq!(labels(&differing_between(alone, base)), ["inputs.c"]);
    assert_eq!(labels(&differing_between(base, alone)), ["inputs.c"]);
    assert_eq!(differing_between(base, base), []);
    let beside = r#"{"inputs": {"a": 1, "b": 3, "c": null}, "docs": null}"#;
    for two in [
        differing_between(beside, base),
        differing_between(base, beside),
    ] {
        assert_eq!(labels(&two), ["inputs.b", "inputs.c"]);
        assert!(!one_input(&two));
    }
    let keyless = r#"{"inputs": {"a": 1, "b": 2}}"#;
    assert_eq!(labels(&differing_between(keyless, base)), ["docs"]);
    assert_eq!(labels(&differing_between(base, keyless)), ["docs"]);
    let changed = r#"{"inputs": {"a": 0, "b": 2}}"#;
    for two in [
        differing_between(changed, base),
        differing_between(base, changed),
    ] {
        assert_eq!(labels(&two), ["inputs.a", "docs"]);
        assert!(!one_input(&two));
    }
}

const PINS: &str = r#"{"p": "1", "q": "2"}"#;
const FILES: &str = r#"{"p": "x", "q": "y"}"#;

fn pinned_world(pins: &str, gates: &str, files: &str) -> String {
    format!(r#"{{"record": {{"pins": {pins}, "gates": {gates}}}, "context.files": {files}}}"#)
}

fn pin(name: &str) -> Differing {
    Differing::Pin(Text::from(name))
}

fn file(name: &str) -> Differing {
    Differing::File(Text::from(name))
}

/// Each changed pin and each changed pinned file is named on its own. A pin with the file of its
/// name is one input, in either order. Two pins with their files, a pin with the file of another
/// name, two pins, and a pin with its file beside a third change are each more than one.
#[test]
fn the_one_input_check_counts_each_changed_pin() {
    let base = pinned_world(PINS, "0", FILES);
    let differing = |pins: &str, gates: &str, files: &str| {
        differing_between(&pinned_world(pins, gates, files), &base)
    };
    let (pins_p, files_p) = (r#"{"p": "9", "q": "2"}"#, r#"{"p": "z", "q": "y"}"#);
    let one = differing(pins_p, "0", files_p);
    assert_eq!(one, [pin("p"), file("p")]);
    assert!(one_input(&one));
    assert!(one_input(&[file("p"), pin("p")]));
    let alone = differing(r#"{"p": null, "q": "2"}"#, "0", FILES);
    assert_eq!(alone, [pin("p")]);
    assert!(one_input(&alone));
    let alone = differing(PINS, "0", r#"{"p": "x", "q": null}"#);
    assert_eq!(alone, [file("q")]);
    assert!(one_input(&alone));
    let (pins_both, files_both) = (r#"{"p": "9", "q": "8"}"#, r#"{"p": "z", "q": "w"}"#);
    let both = differing(pins_both, "0", files_both);
    assert_eq!(both, [pin("p"), pin("q"), file("p"), file("q")]);
    assert!(!one_input(&both));
    let crossed = differing(pins_p, "0", r#"{"p": "x", "q": "w"}"#);
    assert_eq!(crossed, [pin("p"), file("q")]);
    assert!(!one_input(&crossed));
    let pins = differing(pins_both, "0", FILES);
    assert_eq!(pins, [pin("p"), pin("q")]);
    assert!(!one_input(&pins));
    let third = differing(pins_p, "1", files_p);
    let gates = Differing::Other("record.gates".to_owned());
    assert_eq!(third, [pin("p"), gates, file("p")]);
    assert!(!one_input(&third));
}

#[test]
fn the_one_input_check_tells_an_absent_pin_from_a_null_pin() {
    let lacking = pinned_world(r#"{"p": "1"}"#, "0", FILES);
    let holding = pinned_world(r#"{"p": "1", "q": null}"#, "0", FILES);
    assert_eq!(differing_between(&lacking, &holding), [pin("q")]);
    assert_eq!(differing_between(&holding, &lacking), [pin("q")]);
    assert_eq!(differing_between(&holding, &holding), []);
}

/// `differing_inputs` classifies a change to the `record` member whose own name is `pins.p` as
/// [`Differing::Other`]: beside the changed pinned file `p` it is a second input, though its
/// path reads as a pin's.
#[test]
fn the_one_input_check_takes_a_record_member_of_a_dotted_name_for_a_second_input() {
    let world = |member: &str, file: &str| {
        format!(
            r#"{{"record": {{"pins": {{"p": "1"}}, "pins.p": {member}}}, "context.files": {{"p": {file}}}}}"#
        )
    };
    let found = differing_between(&world("1", "\"z\""), &world("0", "\"x\""));
    assert_eq!(labels(&found), ["record.pins.p", "context.files.p"]);
    assert_eq!(found[0], Differing::Other("record.pins.p".to_owned()));
    assert!(!one_input(&found));
    let real = differing_between(
        &world("0", "\"z\"").replace(r#"{"p": "1"}"#, r#"{"p": "9"}"#),
        &world("0", "\"x\""),
    );
    assert_eq!(real, [pin("p"), file("p")]);
    assert!(one_input(&real));
}

/// The same pins in another order are one difference under `record.pins`, alone and beside a
/// changed gate. A pin added between two others keeps their order and is named as that pin. The
/// order of `record`'s own members counts the same way, and the order of the pinned files counts
/// for nothing, since the context takes each file by its key.
#[test]
fn the_one_input_check_counts_a_reorder_of_the_pins_as_one_difference() {
    let base = pinned_world(PINS, "0", FILES);
    let swapped = r#"{"q": "2", "p": "1"}"#;
    let alone = differing_between(&pinned_world(swapped, "0", FILES), &base);
    assert_eq!(labels(&alone), ["record.pins"]);
    assert!(one_input(&alone));
    let beside = differing_between(&pinned_world(swapped, "1", FILES), &base);
    assert_eq!(labels(&beside), ["record.pins", "record.gates"]);
    assert!(!one_input(&beside));
    let added = r#"{"p": "1", "r": "3", "q": "2"}"#;
    let added = differing_between(&pinned_world(added, "0", FILES), &base);
    assert_eq!(added, [pin("r")]);
    let files = r#"{"q": "y", "p": "x"}"#;
    assert_eq!(
        differing_between(&pinned_world(PINS, "0", files), &base),
        []
    );
    let turned =
        format!(r#"{{"record": {{"gates": 0, "pins": {PINS}}}, "context.files": {FILES}}}"#);
    assert_eq!(labels(&differing_between(&turned, &base)), ["record"]);
}

/// A result that one side lacks is a difference where that side called its key, and none where
/// the call ran on the other side alone.
#[test]
fn the_one_input_check_counts_a_result_that_a_called_key_lacks() {
    let holding = r#"{"inputs": {"a": 1}, "results": {"x": {"value": 1}}, "called": ["x"]}"#;
    let unanswered = r#"{"inputs": {"a": 1}, "results": {}, "called": ["x"]}"#;
    let uncalled = r#"{"inputs": {"a": 1}, "results": {}, "called": []}"#;
    assert_eq!(
        labels(&differing_between(holding, unanswered)),
        ["results.x"]
    );
    assert_eq!(
        labels(&differing_between(unanswered, holding)),
        ["results.x"]
    );
    assert_eq!(differing_between(holding, uncalled), []);
    assert_eq!(differing_between(uncalled, holding), []);
    let changed = r#"{"inputs": {"a": 2}, "results": {}, "called": ["x"]}"#;
    let two = differing_between(changed, holding);
    assert_eq!(labels(&two), ["inputs.a", "results.x"]);
    assert!(!one_input(&two));
}

/// Each changed table and each changed member of `committed` is named on its own: one table with
/// two changed pairs is one input, and two tables or two members are two.
#[test]
fn the_one_input_check_counts_each_changed_table() {
    let world = |deferred: &str, confirms: &str, x: &str, y: &str| {
        format!(
            r#"{{"tables": {{"deferred": {deferred}, "owners": [["a", "j"]], "confirms": {confirms}}}, "committed": {{"x": {x}, "y": {y}}}}}"#
        )
    };
    let base = world("[]", r#"[["a", "f"]]"#, "1", "2");
    let pairs = r#"[["g", "why"], ["h", "why"]]"#;
    let one = differing_between(&world(pairs, r#"[["a", "f"]]"#, "1", "2"), &base);
    assert_eq!(labels(&one), ["tables.deferred"]);
    assert!(one_input(&one));
    let two = differing_between(&world(pairs, r#"[["b", "f"]]"#, "1", "2"), &base);
    assert_eq!(labels(&two), ["tables.deferred", "tables.confirms"]);
    assert!(!one_input(&two));
    let members = differing_between(&world("[]", r#"[["a", "f"]]"#, "0", "0"), &base);
    assert_eq!(labels(&members), ["committed.x", "committed.y"]);
    assert!(!one_input(&members));
}

/// The key of `results` that answers a recorded call: the evidence path of a lane, the `episode`
/// file of a fault-injection profile, the evidence directory of a rerun or [`NONE_KEY`] where it
/// is null, and the path of every other call.
fn answer_key(call: &Value) -> Text {
    let call = items(call);
    match string(&call[0]).to_str() {
        Some("lane") => string(&call[3]).clone(),
        Some("fis") => string(at(&call[2], &["episode"])).clone(),
        Some("rerun") if call[1] == Value::Null => Text::from(NONE_KEY),
        _ => string(&call[1]).clone(),
    }
}

/// `arguments` gives the members of a row's first judgment that its control can share: the
/// arguments, the results, the runbook files, the tables the judgment ran under, the owning
/// judges' two reads, and under `called` the key of each result its calls asked for. A refusal
/// ahead of a call leaves that call's result and the second read unrecorded, and a pinned file
/// changes with its pin in the record.
fn arguments(row: &Object) -> Object {
    let judgment = members(&items(row.get("judgments").expect("judgments"))[0]);
    let mut found = full(judgment, None);
    found.remove("receipt");
    for key in ["docs", "owning", "record_sha256", "inputs_sha256"] {
        found.insert(key, judgment.get(key).cloned().unwrap_or(Value::Null));
    }
    let tables = judgment.get("tables").unwrap_or_else(|| passing("tables"));
    found.insert("tables", tables.clone());
    let calls = items(judgment.get("calls").expect("calls"));
    let called = calls.iter().map(answer_key).map(Value::String).collect();
    found.insert("called", Value::Array(called));
    let owning = judgment.get("owning").unwrap_or_else(|| passing("owning"));
    let again = judgment.get("again").cloned();
    found.insert(
        "again",
        again.unwrap_or_else(|| Value::Array(vec![owning.clone()])),
    );
    found
}

#[test]
fn the_second_read_refuses_the_receipt_where_it_differs_from_the_first() {
    let planted = planted();
    let sentence = |names: &str| format!("owning judges {names} changed while the judge ran");
    for (name, names) in [
        (
            "a second read with one digest changed",
            "['hardware-lane.py']",
        ),
        (
            "a second read with three digests changed",
            "['acceptance.py', 'hardware-lane.py', 'select-tests.py']",
        ),
        (
            "a second read with two digests changed out of the first read's order",
            "['hardware-lane.py', 'hit-gate.py']",
        ),
        ("a second read with a further name", "[]"),
    ] {
        let outcomes = replayed(row(name), &planted);
        let refusal = outcomes[0].as_ref().expect_err("a refusal");
        assert_eq!(
            (refusal.kind(), refusal.sentence().to_string()),
            (Kind::Refused, sentence(names))
        );
    }
    let lacking = replayed(row("a second read without a name"), &planted);
    assert_eq!(
        lacking[0].as_ref().expect_err("a fault").kind(),
        Kind::Fault
    );
    let reordered = replayed(row("a second read in another order"), &planted);
    let owning = members(at(
        reordered[0].as_ref().expect("a receipt"),
        &["owning_judges_sha256"],
    ));
    let first = members(passing("owning"));
    let names: Vec<_> = owning
        .iter()
        .map(|(k, _)| k.clone())
        .take(first.len())
        .collect();
    let mut expected: Vec<_> = first.iter().map(|(k, _)| k.clone()).collect();
    expected.reverse();
    assert_eq!(names, expected);
    assert!(replayed(row(PASSING_ROW), &planted)[0].is_ok());
}

const GD2_ITEMS: [&str; 2] = [
    "host-loss-multi-shard-staging",
    "host-loss-multi-shard-staging-safety",
];
const HOLDING: [(&str, u64); 2] = [("re-enrollment-drain", 100), ("origin-load", 2)];
const SEAL: &str = "injection/collected.json";

fn member_mut<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("{key} stands")),
        other => panic!("an object, not {other:?}"),
    }
}

/// `Admission` holds the runbooks' scratch tree and a directory of its own under it for the
/// evidence copies and the reruns. Its fields stand in the order of their drop, the nested ones
/// first: a scratch removes by its path and holds nothing of the directory it lies in, so each
/// evidence copy drops ahead of the directory that holds it, and that directory ahead of the
/// runbooks' tree, on a return and on an unwind. With the tree dropped first, the nested values
/// would remove by names that are released and that another process can take.
struct Admission {
    evidence: std::cell::RefCell<Vec<crate::paths::tests::Scratch>>,
    scratch: crate::paths::tests::Scratch,
    planted: Planted,
}

impl Admission {
    fn new() -> Self {
        let planted = planted();
        let scratch = crate::paths::tests::Scratch::under(&planted.scratch.0, "admission");
        Self {
            planted,
            scratch,
            evidence: std::cell::RefCell::new(Vec::new()),
        }
    }

    fn context(holding: bool) -> Object {
        let mut full = BASES.clone();
        if holding {
            let gamedays = full.get_mut("context.gamedays").expect("the catalog");
            for (budget, value) in HOLDING {
                let budget =
                    member_mut(member_mut(member_mut(gamedays, "budgets"), budget), "value");
                *budget = Value::Integer(crate::json::Integer::from(value));
            }
        }
        full
    }

    fn rerunning(&self, full: &Object, failing: Option<(i32, &'static str)>) -> Rerunning {
        Rerunning {
            catalog: full.get("context.gamedays").expect("the catalog").clone(),
            profiles: full.get("context.fis").expect("the profiles").clone(),
            scratch: self.scratch.0.clone(),
            failing,
        }
    }

    /// `evidence` writes the held fixture into a new directory, applies `edit` to it and, where it
    /// edits, writes each digest the seal names from its file's bytes.
    fn evidence(&self, edit: Option<&dyn Fn(&Path)>) -> std::path::PathBuf {
        let directory = crate::paths::tests::Scratch::under(&self.scratch.0, "evidence");
        let path = directory.0.clone();
        self.evidence.borrow_mut().push(directory);
        crate::gameday::test_support::Fixture::held().write(&path);
        if let Some(edit) = edit {
            edit(&path);
            let mut seal = parsed(&fs::read_to_string(path.join(SEAL)).expect("the seal reads"));
            let files = members(at(&seal, &["files"])).clone();
            let mut digests = Object::new();
            for (rel, _) in files.iter() {
                let data =
                    fs::read(path.join(rel.to_str().expect("a name"))).expect("a sealed file");
                digests.insert(rel.clone(), word(&python::hexdigest(&data)));
            }
            *member_mut(&mut seal, "files") = Value::Object(digests);
            fs::write(path.join(SEAL), json::line(&seal)).expect("the seal is written");
        }
        path
    }

    fn held(&self) -> std::path::PathBuf {
        self.evidence(None)
    }

    fn held_record(&self, holding: bool) -> Value {
        let full = Self::context(holding);
        let held = self.held();
        let again = self
            .rerunning(&full, None)
            .reran(Some(&Text::from(held.to_str().expect("UTF-8"))))
            .expect("the rerun ends");
        members(&again)
            .get("record")
            .unwrap_or_else(|| panic!("the rerun reads {again:?}"))
            .clone()
    }

    /// `admitted` gives GD-2's two items and the receipt's GD-2 evidence entry when `judge` reads
    /// the run record `stated` gives of the held fixture's record, under the seal `pinned` or the
    /// fixture's, for the directory `evidence`, with the budgets that let the judge read the fixture
    /// HELD where `holding`.
    fn admitted(
        &self,
        evidence: Option<&Path>,
        stated: &dyn Fn(Value) -> Value,
        pinned: Option<&str>,
        holding: bool,
        failing: Option<(i32, &'static str)>,
    ) -> (Object, Value, Object) {
        let mut full = Self::context(holding);
        let fixture = self.held_record(holding);
        let run = stated(fixture.clone());
        let gamedays = full.get("context.gamedays").expect("the catalog").clone();
        let entry = items(at(&gamedays, &["entries"]))
            .iter()
            .map(members)
            .find(|entry| entry.get("id") == Some(&word("GD-2")))
            .expect("GD-2's entry");
        let digest = package_digest(
            entry,
            at(&gamedays, &["run_rule"]),
            members(at(&gamedays, &["budgets"])),
            full.get("context.fis").expect("the profiles"),
        )
        .expect("GD-2's digest");
        let package = crate::gameday::test_support::Fixture::held().bytes();
        let package =
            python::hexdigest(package.get(&Text::from("package.json")).expect("a package"));
        let shown = evidence.map(|path| word(path.to_str().expect("UTF-8")));
        let seal = at(&fixture, &["seal", "sha256"]).clone();
        let inputs = full.get_mut("inputs").expect("inputs");
        for each in match member_mut(inputs, "gamedays") {
            Value::Array(entries) => entries,
            other => panic!("a list, not {other:?}"),
        } {
            if members(each).get("id") == Some(&word("GD-2")) {
                let Value::Object(each) = each else {
                    unreachable!("an entry is an object")
                };
                each.insert("package_sha256", word(&package));
                each.insert("catalog_sha256", word(&digest));
                each.insert("evidence", shown.clone().unwrap_or(Value::Null));
                each.insert("seal_sha256", pinned.map_or(seal.clone(), word));
            }
        }
        *member_mut(inputs, "revision") = at(&fixture, &["revision"]).clone();
        *member_mut(inputs, "date") = at(&fixture, &["date"]).clone();
        let mut identity = Object::new();
        identity.insert("record_sha256", word(&"8".repeat(64)));
        identity.insert("date", at(&run, &["date"]).clone());
        let mut stated = Object::new();
        stated.insert("record", run);
        stated.insert("identity", Value::Object(identity));
        let mut result = Object::new();
        result.insert("value", Value::Object(stated));
        let mut results = members(full.get("results").expect("results")).clone();
        results.insert("gd-GD-2", Value::Object(result));
        let mut judges = StandIn::rerunning(results, self.rerunning(&full, failing));
        let got = ran(&Object::new(), &full, &self.planted, &mut judges);
        let receipt = got.expect("a receipt");
        let mut gd2 = Object::new();
        for id in GD2_ITEMS {
            gd2.insert(id, at(&receipt, &["items", id]).clone());
        }
        let shown = at(&receipt, &["evidence", "gamedays", "GD-2"]).clone();
        (gd2, shown, members(&receipt).clone())
    }
}

fn grades(items: &Object) -> Vec<Text> {
    let mut grades: Vec<Text> = items
        .iter()
        .map(|(_, item)| string(at(item, &["grade"])).clone())
        .collect();
    grades.dedup();
    grades
}

fn reasons(items: &Object) -> Vec<String> {
    items
        .iter()
        .map(|(_, item)| string(at(item, &["reason"])).to_string())
        .collect()
}

fn kept(run: Value) -> Value {
    run
}

fn collected_digest() -> String {
    let bytes = crate::gameday::test_support::Fixture::held().bytes();
    python::hexdigest(bytes.get(&Text::from(SEAL)).expect("the seal"))
}

fn texts_of(words: &[&str]) -> Vec<Text> {
    words.iter().map(|word| Text::from(*word)).collect()
}

fn with_seal(run: Value, other: &str) -> Value {
    let mut run = run;
    *member_mut(member_mut(&mut run, "seal"), "sha256") = word(other);
    run
}

#[test]
fn the_judges_held_fixture_is_admitted_on_its_pinned_seal_and_its_rerun() {
    let admission = Admission::new();
    let held = admission.held();
    let (items, shown, receipt) = admission.admitted(Some(&held), &kept, None, true, None);
    assert_eq!(
        at(
            &Value::Object(receipt),
            &["owning_judges_sha256", "gameday-judge"]
        ),
        &word(IMAGE)
    );
    assert_eq!(grades(&items), texts_of(&["VERIFIED"]));
    assert_eq!(reasons(&items), ["GD-2 reads HELD"; 2]);
    let rerun = format!(
        r#"{{"seal_sha256": "{}", "run_status": "COMPLETED", "verdict": "HELD"}}"#,
        collected_digest()
    );
    assert_eq!(at(&shown, &["rerun"]), &parsed(&rerun));
    let (items, _, _) = admission.admitted(Some(&held), &kept, None, false, None);
    assert_eq!(grades(&items), texts_of(&["FAILED"]));
}

fn origin_row_dropped(directory: &Path) {
    let origin = directory.join("origin.jsonl");
    let text = fs::read_to_string(&origin).expect("the origin log reads");
    let rows: Vec<&str> = text.split_inclusive('\n').collect();
    fs::write(&origin, rows[..rows.len() - 1].concat()).expect("the origin log is written");
    let path = directory.join("coverage.json");
    let mut coverage = parsed(&fs::read_to_string(&path).expect("the coverage reads"));
    let lines = member_mut(member_mut(&mut coverage, "origin.jsonl"), "lines");
    let Value::Integer(count) = lines else {
        panic!("a count of lines");
    };
    *lines = Value::Integer(count.minus_one().expect("a count above zero"));
    fs::write(&path, json::line(&coverage)).expect("the coverage is written");
}

#[test]
fn a_directory_sealed_again_after_its_collection_changed_is_refused_against_the_pinned_seal() {
    let admission = Admission::new();
    let pinned = collected_digest();
    let resealed = admission.evidence(Some(&origin_row_dropped));
    let full = Admission::context(true);
    let evidence = Text::from(resealed.to_str().expect("UTF-8"));
    let again = admission
        .rerunning(&full, None)
        .reran(Some(&evidence))
        .expect("the rerun ends");
    let record = at(&again, &["record"]).clone();
    assert_eq!(at(&record, &["run_status"]), &word("COMPLETED"));
    assert_eq!(at(&record, &["verdict"]), &word("HELD"));
    let resealed_sha = string(at(&record, &["seal", "sha256"])).to_string();
    assert_ne!(resealed_sha, pinned);
    let stated = move |_: Value| record.clone();
    let (items, _, _) = admission.admitted(Some(&resealed), &stated, Some(&pinned), true, None);
    assert_eq!(grades(&items), texts_of(&["MISSING"]));
    let reason = format!(
        "the record's seal {resealed_sha} differs from the seal_sha256 {pinned} its inputs entry pins: the record \
         is refused"
    );
    assert_eq!(reasons(&items), [reason.clone(), reason]);
    let (items, _, _) = admission.admitted(Some(&resealed), &kept, Some(&pinned), true, None);
    assert_eq!(grades(&items), texts_of(&["MISSING"]));
    let reason = format!(
        "the evidence's seal {resealed_sha} differs from the seal_sha256 {pinned} its inputs entry pins: the \
         collection was sealed again after the pinned seal, and the record is refused"
    );
    assert_eq!(reasons(&items), [reason.clone(), reason]);
}

#[test]
fn a_seal_refusal_reads_missing_over_a_rerun_that_reads_disproven() {
    let admission = Admission::new();
    let held = admission.held();
    let other = "5".repeat(64);
    let fixture_sha = collected_digest();
    let another = |run: Value| with_seal(run, &"5".repeat(64));
    let (items, shown, _) = admission.admitted(Some(&held), &another, None, false, None);
    assert_eq!(at(&shown, &["rerun", "verdict"]), &word("DISPROVEN"));
    assert_eq!(grades(&items), texts_of(&["MISSING"]));
    let reason = format!(
        "the record's seal {other} differs from the seal_sha256 {fixture_sha} its inputs entry pins: the record \
         is refused"
    );
    assert_eq!(reasons(&items), [reason.clone(), reason]);
    let (items, shown, _) = admission.admitted(Some(&held), &another, Some(&other), false, None);
    assert_eq!(at(&shown, &["rerun", "verdict"]), &word("DISPROVEN"));
    assert_eq!(grades(&items), texts_of(&["MISSING"]));
    let reason = format!(
        "the evidence's seal {fixture_sha} differs from the seal_sha256 {other} its inputs entry pins: the \
         collection was sealed again after the pinned seal, and the record is refused"
    );
    assert_eq!(reasons(&items), [reason.clone(), reason]);
}

fn updated(run: Value, changes: &[(&str, Value)]) -> Value {
    let Value::Object(mut run) = run else {
        panic!("a record is an object");
    };
    for (key, value) in changes {
        run.insert(*key, value.clone());
    }
    Value::Object(run)
}

#[test]
fn a_record_stating_its_objectives_met_over_the_held_fixture_is_refused_by_name() {
    let admission = Admission::new();
    let held = admission.held();
    let met = |run: Value| {
        let mut run = updated(
            run,
            &[
                ("run_status", word("COMPLETED")),
                ("verdict", word("HELD")),
                ("result", word("held on 11 rules")),
            ],
        );
        let Value::Object(rules) = member_mut(&mut run, "rules") else {
            panic!("the rules are an object");
        };
        let names: Vec<Text> = rules.iter().map(|(name, _)| name.clone()).collect();
        for name in names {
            let rule = rules
                .get_mut(name.to_str().expect("a rule's name"))
                .expect("a rule");
            *rule = updated(
                rule.clone(),
                &[
                    ("result", word("held")),
                    ("guardrail", Value::Null),
                    ("past_stop_condition", Value::Bool(false)),
                ],
            );
        }
        run
    };
    let (items, shown, _) = admission.admitted(Some(&held), &met, None, false, None);
    assert_eq!(at(&shown, &["rerun", "verdict"]), &word("DISPROVEN"));
    assert_eq!(grades(&items), texts_of(&["FAILED"]));
    let reason = "the record states COMPLETED HELD and the game-day judge's rerun over the evidence reads \
                  COMPLETED DISPROVEN: the record differs from the rerun's in ['result', 'rules', 'verdict'] and \
                  is refused";
    assert_eq!(reasons(&items), [reason; 2]);
    let objectives = |run: Value| {
        let mut objectives = Object::new();
        for id in GD2_ITEMS {
            objectives.insert(id, word("MET"));
        }
        updated(run, &[("objectives", Value::Object(objectives))])
    };
    let (items, _, _) = admission.admitted(Some(&held), &objectives, None, true, None);
    assert_eq!(grades(&items), texts_of(&["MISSING"]));
    for reason in reasons(&items) {
        assert!(
            reason.ends_with("differs from the rerun's in ['objectives'] and is refused"),
            "{reason}"
        );
    }
    let less = |run: Value| updated(run, &[("verdict", word("INCONCLUSIVE"))]);
    let (items, _, _) = admission.admitted(Some(&held), &less, None, true, None);
    assert_eq!(grades(&items), texts_of(&["MISSING"]));
}

#[test]
fn absent_evidence_leaves_a_held_record_unverified_with_its_reason() {
    let admission = Admission::new();
    let absent = admission.scratch.0.join("never-written");
    let named = Text::from(absent.to_str().expect("UTF-8")).repr();
    for (evidence, reason) in [
        (
            Some(absent.as_path()),
            format!("the evidence directory {named} is absent"),
        ),
        (
            None,
            "the inputs entry names no evidence directory".to_owned(),
        ),
    ] {
        let (items, shown, _) = admission.admitted(evidence, &kept, None, true, None);
        assert_eq!(grades(&items), texts_of(&["UNVERIFIED"]));
        let expected = format!(
            "GD-2 reads HELD, but {reason}, so no rerun of the game-day judge confirms the record"
        );
        assert_eq!(reasons(&items), [expected.clone(), expected]);
        let refused = format!("{reason}, so no rerun of the game-day judge confirms the record");
        assert_eq!(at(&shown, &["rerun", "refused"]), &word(&refused));
    }
    let disproven = |run: Value| updated(run, &[("verdict", word("DISPROVEN"))]);
    let (items, _, _) = admission.admitted(Some(&absent), &disproven, None, true, None);
    assert_eq!(grades(&items), texts_of(&["FAILED"]));
}

#[test]
fn a_wrong_shaped_or_oversized_directory_is_the_judges_refusal_passed_on() {
    // `oversized` extends `origin.jsonl` to this length.
    let past: u64 = (64 << 20) + 1;
    crate::hit_gate::test_support::fitting(
        Path::new("origin.jsonl"),
        usize::try_from(past).expect("the length fits usize"),
    );
    let admission = Admission::new();
    let stray = |directory: &Path| {
        fs::write(directory.join("notes.txt"), "an operator's note\n").expect("a stray file");
    };
    let wrong = admission.evidence(Some(&stray));
    let (items, _, receipt) = admission.admitted(Some(&wrong), &kept, None, true, None);
    assert_eq!(grades(&items), texts_of(&["UNVERIFIED"]));
    let named = |path: &Path| Text::from(path.to_str().expect("UTF-8")).repr();
    let refusal = format!(
        "the game-day judge refuses the evidence directory {}: notes.txt is no file of the layout",
        named(&wrong)
    );
    let expected = format!("GD-2 reads HELD, but {refusal}");
    assert_eq!(reasons(&items), [expected.clone(), expected]);
    assert_eq!(
        at(
            &Value::Object(receipt),
            &["owning_judges_sha256", "gameday-judge"]
        ),
        &word(IMAGE)
    );
    let oversized = |directory: &Path| {
        let origin = fs::OpenOptions::new()
            .write(true)
            .open(directory.join("origin.jsonl"))
            .expect("the origin log opens");
        crate::hit_gate::test_support::sparse(&origin, past);
    };
    let big = admission.evidence(Some(&oversized));
    let (items, shown, _) = admission.admitted(Some(&big), &kept, None, true, None);
    assert_eq!(grades(&items), texts_of(&["UNVERIFIED"]));
    let refused = format!(
        "the game-day judge refuses the evidence directory {}: origin.jsonl holds more than 67108864 bytes",
        named(&big)
    );
    assert_eq!(at(&shown, &["rerun", "refused"]), &word(&refused));
    let held = admission.held();
    let failing = Some((3, "a failure the tool words no sentence for\n"));
    let (items, shown, _) = admission.admitted(Some(&held), &kept, None, true, failing);
    assert_eq!(grades(&items), texts_of(&["UNVERIFIED"]));
    let refused = format!(
        "the game-day judge fails on the evidence directory {}: exit 3: a failure the tool words no sentence for",
        named(&held)
    );
    assert_eq!(at(&shown, &["rerun", "refused"]), &word(&refused));
}

#[test]
fn a_rerun_marked_as_the_mirror_reproduces_the_stated_record() {
    let judgment = judgment_of(PASSING_ROW);
    let full = full(judgment, None);
    let mut results = members(full.get("results").expect("results")).clone();
    let mut mirror = Object::new();
    mirror.insert("mirror", Value::Bool(true));
    results.insert("ev-GD-2", Value::Object(mirror));
    let got = ran(judgment, &full, &planted(), &mut StandIn::new(results));
    outcome_holds(PASSING_ROW, &got, judgment, &full);
    let rerun = at(
        got.as_ref().expect("a receipt"),
        &["evidence", "gamedays", "GD-2", "rerun"],
    );
    assert_eq!(at(rerun, &["seal_sha256"]), &word(&"d".repeat(64)));
}

const FAULTS: [(&str, &str); 10] = [
    (
        "a game-day result with missing whose record is no object",
        "the game-day run record is no object",
    ),
    (
        "a game-day result that is no object",
        "the game-day judge's result for GD-1 is no object",
    ),
    (
        "a game-day result whose record is no object",
        "the run record is no object",
    ),
    (
        "a rerun result that is no object",
        "the rerun's result is no object",
    ),
    (
        "an acceptance result that is no object",
        "the evidence is no object",
    ),
    (
        "a lane result that is no object",
        "the lane entry is no object: ['x']",
    ),
    (
        "a second read without a name",
        "the second read names no owning judge 'hit-gate.py'",
    ),
    (
        "a lane result that is a text where no item reads the lane",
        "the evidence is no object",
    ),
    (
        "a GD-2 result with missing beside a rerun that is a nonempty list",
        "the evidence is no object",
    ),
    (
        "a GD-2 result with missing beside a rerun that is an empty list",
        "the rerun is no object",
    ),
];

#[test]
fn each_fault_row_faults_with_the_library_s_sentence_for_its_step() {
    let mut recorded = std::collections::BTreeSet::new();
    for each in rows().iter().map(members) {
        let name = string(each.get("name").expect("a name")).to_string();
        for (at, judgment) in items(each.get("judgments").expect("judgments"))
            .iter()
            .enumerate()
        {
            let outcome = members(judgment).get("outcome").expect("an outcome");
            if matches!(outcome, Value::Object(found) if found.get("fault").is_some()) {
                recorded.insert((name.clone(), at));
            }
        }
    }
    let listed: std::collections::BTreeSet<_> = FAULTS
        .iter()
        .map(|(name, _)| ((*name).to_owned(), 0))
        .collect();
    assert_eq!(recorded, listed);
    let planted = planted();
    let mut got = Vec::new();
    for (name, _) in FAULTS {
        let outcomes = replayed(row(name), &planted);
        let fault = outcomes[0].as_ref().expect_err("a fault");
        assert_eq!(fault.kind(), Kind::Fault, "{name}");
        got.push((name, fault.sentence().to_string()));
    }
    let expected: Vec<_> = FAULTS
        .iter()
        .map(|(name, sentence)| (*name, (*sentence).to_owned()))
        .collect();
    assert_eq!(got, expected);
}

fn replaced_once(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "the text holds {from}");
    text.replacen(from, to, 1)
}

#[test]
fn the_rows_reader_refuses_a_companion_of_other_bytes_or_no_commit() {
    assert!(admitted(ROWS, CHECK, RUNBOOK_ROWS).is_ok());
    let check = format!("{CHECK} ");
    let runbooks = format!("{RUNBOOK_ROWS} ");
    assert_eq!(
        admitted(ROWS, &check, RUNBOOK_ROWS).err().as_deref(),
        Some("the rows file names another check_sha256")
    );
    assert_eq!(
        admitted(ROWS, CHECK, &runbooks).err().as_deref(),
        Some("the rows file names another runbooks_sha256")
    );
    for (name, companion) in [("check", CHECK), ("runbooks", RUNBOOK_ROWS)] {
        let parsed = members(&parsed(companion)).clone();
        let commit = json::line(head_text(&parsed, "commit").expect("a commit"));
        for malformed in ["null", "\"\"", "\"zz\""] {
            let changed = replaced_once(
                companion,
                &format!("\"commit\": {commit}"),
                &format!("\"commit\": {malformed}"),
            );
            let rows = replaced_once(
                ROWS,
                &format!("\"{name}_commit\": {commit}"),
                &format!("\"{name}_commit\": {malformed}"),
            );
            let rows = replaced_once(
                &rows,
                &python::hexdigest(companion.as_bytes()),
                &python::hexdigest(changed.as_bytes()),
            );
            let got = if name == "check" {
                admitted(&rows, &changed, RUNBOOK_ROWS)
            } else {
                admitted(&rows, CHECK, &changed)
            };
            let wanted = format!("the {name} rows file names no commit");
            assert_eq!(got.err(), Some(wanted), "{name} {malformed}");
        }
        let other = replaced_once(
            ROWS,
            &format!("\"{name}_commit\": {commit}"),
            &format!("\"{name}_commit\": \"{}\"", "0".repeat(40)),
        );
        let wanted = format!("the rows file names another {name}_commit");
        assert_eq!(admitted(&other, CHECK, RUNBOOK_ROWS).err(), Some(wanted));
        let file = format!("\"{name}\": \"{name}_recorded.json\"");
        let renamed = replaced_once(ROWS, &file, &format!("\"{name}\": \"other.json\""));
        let wanted = format!("the rows file names another {name}");
        assert_eq!(admitted(&renamed, CHECK, RUNBOOK_ROWS).err(), Some(wanted));
    }
}

fn sixty_four_fs_with(at: usize, other: char) -> String {
    let mut digest = vec!['f'; 64];
    digest[at] = other;
    digest.into_iter().collect()
}

#[test]
fn the_rows_reader_takes_a_digest_of_sixty_four_lowercase_hex_characters_alone() {
    let cycled = |alphabet: &str| alphabet.chars().cycle().take(64).collect::<String>();
    let quoted = |digest: &str| format!("\"{digest}\"");
    for key in ["judge_sha256", "tree_action_sha256"] {
        let value = json::line(head_text(&DOCUMENT, key).expect("a digest"));
        let read = |token: &str| {
            let rows = replaced_once(
                ROWS,
                &format!("\"{key}\": {value}"),
                &format!("\"{key}\": {token}"),
            );
            admitted(&rows, CHECK, RUNBOOK_ROWS).map(|_| ())
        };
        for inside in [
            cycled("abcdef"),
            cycled("0123456789"),
            cycled("0123456789abcdef"),
        ] {
            assert_eq!(inside.len(), 64);
            assert_eq!(read(&quoted(&inside)), Ok(()), "{key} {inside}");
        }
        let wanted = format!("the rows file names no {key}");
        for outside in [
            cycled("g"),
            sixty_four_fs_with(63, 'g'),
            sixty_four_fs_with(0, 'g'),
            sixty_four_fs_with(31, ':'),
            sixty_four_fs_with(31, '/'),
            sixty_four_fs_with(31, 'A'),
            cycled("ABCDEF"),
        ] {
            assert_eq!(outside.len(), 64);
            let got = read(&quoted(&outside));
            assert_eq!(got, Err(wanted.clone()), "{key} {outside}");
        }
        let (longer, shorter) = ("f".repeat(65), "f".repeat(63));
        for malformed in ["1", "\"abc\"", &quoted(&longer), &quoted(&shorter)] {
            let got = read(malformed);
            assert_eq!(got, Err(wanted.clone()), "{key} {malformed}");
        }
    }
}

#[test]
fn first_difference_names_the_path_where_two_values_differ() {
    let one = parsed(r#"{"a": [1, {"b": "x"}], "c": null}"#);
    assert_eq!(first_difference(&one, &one.clone(), ""), None);
    let reordered = parsed(r#"{"c": null, "a": [1, {"b": "x"}]}"#);
    assert!(first_difference(&one, &reordered, "").is_some_and(|at| at.starts_with(": keys")));
    let nested = parsed(r#"{"a": [1, {"b": "y"}], "c": null}"#);
    assert_eq!(
        first_difference(&one, &nested, ""),
        Some("/a/1/b: \"x\" against \"y\"".to_owned())
    );
    let shorter = parsed(r#"{"a": [1], "c": null}"#);
    assert!(first_difference(&one, &shorter, "").is_some_and(|at| at.starts_with("/a: ")));
    let scalar = parsed(r#"{"a": [1, {"b": "x"}], "c": 0}"#);
    assert_eq!(
        first_difference(&one, &scalar, ""),
        Some("/c: null against 0".to_owned())
    );
}

/// `faulted` writes `Fault` for the class of a text that holds a recorded fault's class and
/// sentence, and keeps a text that holds that class with another sentence.
#[test]
fn faulted_rewrites_the_recorded_faults_alone() {
    let full = members(&parsed(
        r#"{"results": {"lane": {"fault": "ValueError", "sentence": "bad lane"}}}"#,
    ))
    .clone();
    let receipt = parsed(
        r#"{"lane": "refused: ValueError: bad lane", "reason": "x; refused: ValueError: bad lane", "review": "refused: ValueError: stated"}"#,
    );
    let expected = parsed(
        r#"{"lane": "refused: Fault: bad lane", "reason": "x; refused: Fault: bad lane", "review": "refused: ValueError: stated"}"#,
    );
    let got = faulted(&receipt, &full);
    assert_eq!(first_difference(&got, &expected, ""), None);
    let changed = parsed(
        r#"{"lane": "refused: Fault: bad lane", "reason": "x; refused: Fault: bad lane", "review": "refused: Fault: stated"}"#,
    );
    assert!(first_difference(&got, &changed, "").is_some());
}

fn judgment_of(name: &str) -> &'static Object {
    members(&items(row(name).get("judgments").expect("judgments"))[0])
}

#[test]
fn an_error_of_the_second_read_is_judge_s_error() {
    let judgment = judgment_of(PASSING_ROW);
    let full = full(judgment, None);
    let results = members(full.get("results").expect("results")).clone();
    let planted = planted();
    for refusal in [
        Refusal::refused(Text::from("the owning judges are unreadable")),
        Refusal::fault(Text::from("the owning judges' read failed")),
    ] {
        let mut judges = StandIn::new(results.clone());
        let wanted = refusal.clone();
        let got = ran_with(judgment, &full, &planted, &mut judges, &mut || {
            Err(refusal.clone())
        });
        assert_eq!(got, Err(wanted));
    }
    assert!(replayed(row(PASSING_ROW), &planted)[0].is_ok());
}

/// `TwoReads` judges the passing row over one planted tree, each time under a first read of the
/// owning judges' digests and the second read that `again` returns.
struct TwoReads {
    judgment: &'static Object,
    full: Object,
    planted: Planted,
}

impl TwoReads {
    fn new() -> Self {
        let judgment = judgment_of(PASSING_ROW);
        Self {
            judgment,
            full: full(judgment, None),
            planted: planted(),
        }
    }

    fn judged(&self, first: &Object, second: &Object) -> Result<Value, Refusal> {
        let mut judgment = self.judgment.clone();
        judgment.insert("owning", Value::Object(first.clone()));
        let results = members(self.full.get("results").expect("results")).clone();
        let mut judges = StandIn::new(results);
        ran_with(
            &judgment,
            &self.full,
            &self.planted,
            &mut judges,
            &mut || Ok(second.clone()),
        )
    }
}

fn changed(names: &str) -> Result<Value, Refusal> {
    let sentence = format!("owning judges {names} changed while the judge ran");
    Err(Refusal::refused(Text::from(sentence)))
}

/// The two reads compare as Python compares two dicts of decoded JSON, whose `NaN` members are one
/// object: a `NaN` under one name in both reads gives the receipt, whose `owning_judges_sha256`
/// holds that `NaN` under its name, and a further changed digest gives the refusal naming both
/// names, since each name's digests compare by `!=`. A `NaN` in either read against a hex text in
/// the other gives the refusal naming that judge.
#[test]
fn a_nan_digest_in_both_reads_gives_the_receipt() {
    let reads = TwoReads::new();
    let hex = members(passing("owning")).clone();
    let mut nan = hex.clone();
    nan.insert("select-tests.py", Value::Float(f64::NAN));
    let receipt = reads.judged(&nan, &nan).expect("a receipt");
    let mut expected = nan.clone();
    expected.insert("gameday-judge", Value::Null);
    assert_eq!(
        json::line(at(&receipt, &["owning_judges_sha256"])),
        json::line(&Value::Object(expected))
    );
    let mut further = nan.clone();
    further.insert("acceptance.py", word(&"0".repeat(64)));
    assert_eq!(
        reads.judged(&nan, &further),
        changed("['acceptance.py', 'select-tests.py']")
    );
    for (first, second) in [(&nan, &hex), (&hex, &nan)] {
        assert_eq!(reads.judged(first, second), changed("['select-tests.py']"));
    }
}

/// `renamed` replaces the name `from` with `to` and preserves the order of the names.
fn renamed(owning: &Object, from: &str, to: &str) -> Object {
    assert!(owning.get(from).is_some(), "{from} stands");
    let mut found = Object::new();
    for (name, digest) in owning.iter() {
        let name = if *name == from {
            Text::from(to)
        } else {
            name.clone()
        };
        found.insert(name, digest.clone());
    }
    assert_eq!(found.len(), owning.len(), "{to} is a new name");
    found
}

/// A same-length second read with one name replaced faults on the name it lacks: the two maps
/// compare by their names, and the refusal's list reads each name of the first read in the
/// second.
#[test]
fn a_second_read_of_the_same_length_under_another_name_faults_on_the_name_it_lacks() {
    let reads = TwoReads::new();
    let owning = members(passing("owning")).clone();
    let other = renamed(&owning, "hit-gate.py", "other.py");
    let sentence = "the second read names no owning judge 'hit-gate.py'";
    assert_eq!(
        reads.judged(&owning, &other),
        Err(Refusal::fault(Text::from(sentence)))
    );
    let unchanged = reads.judged(&owning, &owning);
    assert!(unchanged.is_ok(), "{unchanged:?}");
}

/// The two reads compare by value across the kinds of number. The integer 1 in the first read and
/// the float 1.0 in the second under one name give the receipt, which holds the second read's
/// float. The integer 2 or the float 1.5 in the second read gives the refusal naming that judge,
/// and the float 1.0 beside another judge's changed digest gives the refusal naming the other
/// judge alone.
#[test]
fn a_digest_equal_across_two_kinds_of_number_gives_the_receipt_with_the_second_read_s_value() {
    let reads = TwoReads::new();
    let with = |digest: &str| {
        let mut owning = members(passing("owning")).clone();
        owning.insert("hit-gate.py", parsed(digest));
        owning
    };
    let (integer, float) = (with("1"), with("1.0"));
    assert!(matches!(
        integer.get("hit-gate.py"),
        Some(Value::Integer(_))
    ));
    assert!(matches!(float.get("hit-gate.py"), Some(Value::Float(_))));
    let receipt = reads.judged(&integer, &float);
    let digest = receipt
        .as_ref()
        .map(|receipt| json::line(at(receipt, &["owning_judges_sha256", "hit-gate.py"])));
    assert_eq!(digest, Ok("1.0".to_owned()));
    for unequal in ["2", "1.5"] {
        let got = reads.judged(&integer, &with(unequal));
        assert_eq!(got, changed("['hit-gate.py']"), "{unequal}");
    }
    let mut beside = float.clone();
    beside.insert("acceptance.py", word(&"0".repeat(64)));
    assert_eq!(
        reads.judged(&integer, &beside),
        changed("['acceptance.py']")
    );
}

/// The row's `owners` omit GD-14, so its items grade UNVERIFIED and unjudged; adding GD-14 to
/// `confirms` alone makes `judge` fault before any judge call, even when `confirms` names only
/// GD-14 and `owners` names only GD-2.
#[test]
fn a_confirming_function_of_a_package_no_judge_owns_faults() {
    let name =
        "test_a_package_no_script_judges_reads_unjudged_on_its_producers_met_and_never_verified";
    let judgment = judgment_of(name);
    let full = full(judgment, None);
    let planted = planted();
    let control = replayed(row(name), &planted);
    let ids = gameday_items("GD-14");
    assert!(!ids.is_empty());
    for id in &ids {
        let id = string(id).to_str().expect("an id");
        let graded = at(receipt(&control[0]).get("items").expect("items"), &[id]);
        assert_eq!(at(graded, &["grade"]), &word("UNVERIFIED"), "{id}");
        assert_eq!(at(graded, &["unjudged"]), &Value::Bool(true), "{id}");
    }
    let mut tables = members(judgment.get("tables").expect("tables")).clone();
    let mut confirms = items(tables.get("confirms").expect("confirms")).to_vec();
    confirms.push(parsed(r#"["GD-14", "neither"]"#));
    tables.insert("confirms", Value::Array(confirms));
    let mut unowned = judgment.clone();
    unowned.insert("tables", Value::Object(tables));
    let results = members(full.get("results").expect("results")).clone();
    let mut judges = StandIn::new(results);
    let got = ran_with(&unowned, &full, &planted, &mut judges, &mut || {
        panic!("no second read")
    });
    let sentence = "the confirming function of 'GD-14' names a package of no owning judge";
    assert_eq!(got, Err(Refusal::fault(Text::from(sentence))));
    assert!(judges.calls().is_empty());
    let owners = pairs(at(judgment.get("tables").expect("tables"), &["owners"]));
    assert_eq!(owners, [("GD-2".to_owned(), "gameday-judge".to_owned())]);
    let mut tables = members(judgment.get("tables").expect("tables")).clone();
    tables.insert("confirms", parsed(r#"[["GD-14", "neither"]]"#));
    let mut swapped = judgment.clone();
    swapped.insert("tables", Value::Object(tables));
    let results = members(full.get("results").expect("results")).clone();
    let mut judges = StandIn::new(results);
    let owning = members(passing("owning")).clone();
    let mut reads = 0;
    let got = ran_with(&swapped, &full, &planted, &mut judges, &mut || {
        reads += 1;
        Ok(owning.clone())
    });
    let got = got.map(|_| "a receipt");
    assert_eq!(got, Err(Refusal::fault(Text::from(sentence))));
    assert_eq!(reads, 0);
    assert!(judges.calls().is_empty());
}

#[test]
fn the_first_call_s_refusal_holds_no_read_from_before_the_judgment() {
    let judgment = judgment_of("the lane judge refuses");
    let full = full(judgment, None);
    let results = members(full.get("results").expect("results")).clone();
    let planted = planted();
    let mut stale = Object::new();
    stale.insert("stale", word(&python::hexdigest(b"stale")));
    let read = |judges: StandIn| {
        let mut judges = judges.primed(stale.clone());
        let got = ran(judgment, &full, &planted, &mut judges).expect("a receipt");
        let path = ["evidence", "lanes", "[\"workspace\", null]", "read"];
        members(at(&got, &path))
            .iter()
            .map(|(key, _)| key.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(read(StandIn::new(results.clone())), ["lane"]);
    assert_eq!(read(StandIn::unforgetting(results)), ["stale", "lane"]);
}

fn panicking(_: &Value) -> Result<Value, Refusal> {
    panic!("the projection runs on evidence that takes none")
}

#[test]
fn evidence_that_reads_as_false_is_null_and_other_evidence_takes_its_projection() {
    for falsy in ["null", "false", "0", "0.0", "\"\"", "[]", "{}"] {
        let got = evidence_identity(&parsed(falsy), Some(&panicking));
        assert_eq!(got, Ok(Value::Null), "{falsy}");
    }
    let refused = |text: &str| evidence_identity(&parsed(text), Some(&panicking));
    assert_eq!(
        refused(r#"{"missing": "gone"}"#),
        Ok(parsed(r#"{"refused": "gone", "read": {}}"#))
    );
    assert_eq!(
        refused(r#"{"missing": null, "read": {"a": "b"}}"#),
        Ok(parsed(r#"{"refused": null, "read": {"a": "b"}}"#))
    );
    assert_eq!(
        refused(r#"{"missing": "gone", "read": null}"#),
        Ok(parsed(r#"{"refused": "gone", "read": null}"#))
    );
    let local = word("borrowed");
    let borrowing = |v: &Value| Ok(Value::Array(vec![local.clone(), v.clone()]));
    for shown in [
        r#"["x"]"#,
        r#"["x", "y"]"#,
        r#"["a missing one"]"#,
        r#"["x", "missing one"]"#,
        r#"["xmissingy"]"#,
        r#"[["missing"]]"#,
        r#""text""#,
        r#"{"identity": 1}"#,
    ] {
        let got = evidence_identity(&parsed(shown), Some(&borrowing));
        assert_eq!(got, Ok(Value::Array(vec![local.clone(), parsed(shown)])));
    }
    assert_eq!(
        evidence_identity(&parsed(r#"{"a": 1}"#), None),
        Ok(Value::Null)
    );
    assert_eq!(
        evidence_identity(&parsed(r#"{"identity": 7}"#), None),
        Ok(parsed("7"))
    );
    let number = "the evidence is a number or a boolean";
    let list = "the evidence is a list that holds missing";
    let text = "the evidence is a text that holds missing";
    for (fault, sentence) in [
        ("1", number),
        ("true", number),
        ("2.5", number),
        (r#"["missing"]"#, list),
        (r#"["x", "missing"]"#, list),
        (r#"["missing", "x"]"#, list),
        (r#"["x", "missing", "y"]"#, list),
        (r#""a missing one""#, text),
        (r#""xmissingy""#, text),
    ] {
        let got = evidence_identity(&parsed(fault), Some(&panicking));
        assert_eq!(got, Err(Refusal::fault(Text::from(sentence))), "{fault}");
    }
    for fault in [r#"["x"]"#, r#""text""#] {
        let got = evidence_identity(&parsed(fault), None);
        let sentence = Text::from("the evidence is no object");
        assert_eq!(got, Err(Refusal::fault(sentence)), "{fault}");
    }
}

#[test]
fn objectives_of_reads_an_object_and_faults_on_a_record_that_is_none() {
    let of = |text: &str| objectives_of(&parsed(text)).map(Value::Object);
    assert_eq!(of("{}"), Ok(empty()));
    assert_eq!(of(r#"{"record": {}}"#), Ok(empty()));
    assert_eq!(of(r#"{"record": {"objectives": ["x"]}}"#), Ok(empty()));
    assert_eq!(
        of(r#"{"record": {"objectives": {"a": "MET"}}}"#),
        Ok(parsed(r#"{"a": "MET"}"#))
    );
    for fault in [r#"{"record": null}"#, r#"{"record": [1]}"#, "[1]"] {
        assert_eq!(of(fault).map_err(|e| e.kind()), Err(Kind::Fault), "{fault}");
    }
}

#[test]
fn a_receipt_over_a_non_finite_exception_field_renders() {
    let planted = planted();
    for (name, count) in [
        (
            "test_a_non_finite_exception_field_is_listed_empty_and_the_receipt_renders",
            3,
        ),
        (
            "test_a_rejected_exception_keeps_only_its_declared_fields",
            1,
        ),
    ] {
        let outcomes = replayed(row(name), &planted);
        assert_eq!(outcomes.len(), count, "{name}");
        for outcome in &outcomes {
            let whole = Value::Object(receipt(outcome).clone());
            assert!(json::indented_by(&whole, 1).is_ok(), "{name}");
        }
    }
}

fn outcome_line(outcome: &Result<Value, Refusal>) -> String {
    match outcome {
        Ok(receipt) => json::line(receipt),
        Err(refusal) => format!("{:?} {}", refusal.kind(), refusal.sentence()),
    }
}

#[test]
fn a_rerun_member_of_gd_2_s_result_gives_way_to_the_separate_rerun() {
    let name = "a GD-2 result that holds rerun";
    let stated = at(
        full(judgment_of(name), None)
            .get("results")
            .expect("results"),
        &["gd-GD-2", "value", "rerun"],
    )
    .clone();
    assert_eq!(
        stated,
        parsed(r#"{"missing": "a member the separate rerun replaces"}"#)
    );
    let planted = planted();
    let got = replayed(row(name), &planted);
    let control = replayed(row(PASSING_ROW), &planted);
    assert_eq!(outcome_line(&got[0]), outcome_line(&control[0]));
    let calls = shown_calls(items(judgment_of(name).get("calls").expect("calls")));
    let at = calls
        .iter()
        .position(|call| call == "gameday \"gd-GD-2\"")
        .expect("GD-2 is judged");
    assert_eq!(calls[at + 1], "rerun \"ev-GD-2\"");
}

#[test]
fn a_rerun_member_of_gd_2_s_result_gives_way_to_a_separate_rerun_with_another_image() {
    let name = "a GD-2 result that holds a rerun with another image";
    let results = full(judgment_of(name), None);
    let results = results.get("results").expect("results");
    let stated = at(results, &["gd-GD-2", "value", "rerun", "image_sha256"]);
    let separate = at(results, &["ev-GD-2", "value", "image_sha256"]);
    assert_eq!(
        (stated, separate),
        (&word(&"e".repeat(64)), &word(&"f".repeat(64)))
    );
    let planted = planted();
    let got = replayed(row(name), &planted);
    let control = replayed(row("a rerun of the record form with an image"), &planted);
    assert_eq!(outcome_line(&got[0]), outcome_line(&control[0]));
    let owning = at(
        got[0].as_ref().expect("a receipt"),
        &["owning_judges_sha256"],
    );
    assert_eq!(at(owning, &["gameday-judge"]), separate);
    let calls = shown_calls(items(judgment_of(name).get("calls").expect("calls")));
    let at = calls
        .iter()
        .position(|call| call == "gameday \"gd-GD-2\"")
        .expect("GD-2 is judged");
    assert_eq!(calls[at + 1], "rerun \"ev-GD-2\"");
}

/// GD-2's items grade by the `record` of the separate rerun. In the control, the rerun inside
/// GD-2's result and the separate rerun both hold the stated record, and the items grade
/// VERIFIED. When only the separate rerun's `record.verdict` changes to DISPROVEN, `judge`
/// refuses the stated record because the verdicts differ and grades the items FAILED, the
/// grade of a causal DISPROVEN. The receipt shows the separate rerun's `identity`, which reads
/// HELD, and its `image_sha256`.
#[test]
fn a_separate_rerun_of_another_record_grades_gd_2_over_the_rerun_its_result_holds() {
    let name = "a GD-2 result that holds a rerun with another image";
    let judgment = judgment_of(name);
    let planted = planted();
    let control = replayed(row(name), &planted);
    for id in GD2_ITEMS {
        assert_eq!(grade(receipt(&control[0]), id), &word("VERIFIED"), "{id}");
    }
    let mut full = full(judgment, None);
    let results = full.get_mut("results").expect("results");
    let stated = at(results, &["gd-GD-2", "value", "record"]).clone();
    assert_eq!(at(results, &["ev-GD-2", "value", "record"]), &stated);
    let disproven = parsed(r#"[["set", ["ev-GD-2", "value", "record", "verdict"], "DISPROVEN"]]"#);
    apply(results, &disproven);
    let inner = at(results, &["gd-GD-2", "value", "rerun", "record"]);
    assert_eq!(inner, &stated);
    let mut judges = StandIn::new(members(results).clone());
    let got = ran(judgment, &full, &planted, &mut judges);
    assert_eq!(judges.calls(), items(judgment.get("calls").expect("calls")));
    let got = got.expect("a receipt");
    let reason = "the record states COMPLETED HELD and the game-day judge's rerun over the evidence \
                  reads COMPLETED DISPROVEN: the record differs from the rerun's in ['verdict'] and is \
                  refused";
    for id in GD2_ITEMS {
        assert_eq!(at(&got, &["items", id, "grade"]), &word("FAILED"), "{id}");
        assert_eq!(at(&got, &["items", id, "reason"]), &word(reason), "{id}");
    }
    let shown = ["evidence", "gamedays", "GD-2", "rerun"];
    let rerun = format!(
        r#"{{"seal_sha256": "{}", "run_status": "COMPLETED", "verdict": "HELD"}}"#,
        "d".repeat(64)
    );
    assert_eq!(at(&got, &shown), &parsed(&rerun));
    assert_eq!(
        at(&got, &["owning_judges_sha256", "gameday-judge"]),
        &word(&"f".repeat(64))
    );
}

fn gameday_items(package: &str) -> Vec<Value> {
    let record = members(BASES.get("record").expect("a record"));
    let source = word(&format!("gameday:{package}"));
    ids_of(record, |item| item.get("source") == Some(&source))
}

#[test]
fn a_game_day_result_s_input_replaces_the_inputs_entry_it_is_graded_by() {
    let planted = planted();
    let got = replayed(
        row("a game-day result whose input names another catalog digest"),
        &planted,
    );
    let control = replayed(row(PASSING_ROW), &planted);
    let ids = gameday_items("GD-1");
    assert!(!ids.is_empty());
    for id in &ids {
        let id = string(id).to_str().expect("an id");
        assert_eq!(grade(receipt(&got[0]), id), &word("STALE"), "{id}");
        assert_eq!(grade(receipt(&control[0]), id), &word("VERIFIED"), "{id}");
    }
}

#[test]
fn a_deferred_gate_reaches_the_whole_check_from_the_caller_s_table() {
    let name = "the committed deferred gates";
    let deferred = at(
        judgment_of(name).get("tables").expect("tables"),
        &["deferred"],
    );
    assert_eq!(items(deferred).len(), 2);
    let planted = planted();
    let got = replayed(row(name), &planted);
    let refusal = got[0].as_ref().expect_err("a refusal");
    let opening =
        Text::from("malformed readiness record: gate hardware-multi-shard is lifted while ");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert!(refusal.sentence().starts_with(&opening), "{refusal:?}");
    assert!(items(judgment_of(name).get("calls").expect("calls")).is_empty());
    assert!(replayed(row(PASSING_ROW), &planted)[0].is_ok());
}

#[test]
fn a_deferred_gate_s_reason_comes_from_the_caller_s_table() {
    let name = "a deferred gate the caller names with its own reason";
    let got = replayed(row(name), &planted());
    let sentence = "malformed readiness record: gate hardware-multi-shard is lifted while the caller \
                    defers this gate for one judgment";
    assert_eq!(got[0], Err(Refusal::refused(Text::from(sentence))));
    let judgment = judgment_of(name);
    assert!(items(judgment.get("calls").expect("calls")).is_empty());
    assert_eq!(judgment.get("again"), Some(&Value::Array(Vec::new())));
}

/// With the first deferred gate left unlifted, `judge` refuses the lift of the second pair's gate
/// with the second pair's reason. Under the first pair alone, the same record gives the receipt,
/// whose `gates` hold the first pair's reason.
#[test]
fn the_second_deferred_pair_reaches_the_whole_check() {
    let named = judgment_of("a deferred gate the caller names with its own reason");
    let mut tables = named.get("tables").expect("tables").clone();
    let second =
        r#"[["set", ["deferred", 1, 1], "the caller defers the second gate on its own ground"]]"#;
    apply(&mut tables, &parsed(second));
    let deferred = pairs(at(&tables, &["deferred"]));
    let gates: Vec<&str> = deferred.iter().map(|(gate, _)| gate.as_str()).collect();
    assert_eq!(gates, ["hardware-multi-shard", "fis-multi-attach"]);
    assert_ne!(deferred[0].1, deferred[1].1);
    let judgment = judgment_of(PASSING_ROW);
    let mut full = full(judgment, None);
    let unlifted = parsed(r#"[["set", ["gates", "hardware-multi-shard", "lifted"], false]]"#);
    apply(full.get_mut("record").expect("a record"), &unlifted);
    let results = members(full.get("results").expect("results")).clone();
    let planted = planted();
    let mut both = judgment.clone();
    both.insert("tables", tables.clone());
    let mut judges = StandIn::new(results.clone());
    let owning = members(passing("owning")).clone();
    let mut reads = 0;
    let got = ran_with(&both, &full, &planted, &mut judges, &mut || {
        reads += 1;
        Ok(owning.clone())
    });
    let got = got.map(|_| "a receipt");
    let sentence = "malformed readiness record: gate fis-multi-attach is lifted while the caller \
                    defers the second gate on its own ground";
    assert_eq!(got, Err(Refusal::refused(Text::from(sentence))));
    assert_eq!(reads, 0);
    assert!(judges.calls().is_empty());
    let mut first = members(&tables).clone();
    let pair = items(at(&tables, &["deferred"]))[0].clone();
    first.insert("deferred", Value::Array(vec![pair]));
    let mut one = judgment.clone();
    one.insert("tables", Value::Object(first));
    let got = ran(&one, &full, &planted, &mut StandIn::new(results));
    let gates = members(at(got.as_ref().expect("a receipt"), &["gates"]));
    assert_eq!(
        gates
            .get("hardware-multi-shard")
            .map(|gate| at(gate, &["reasons"])),
        Some(&parsed(
            r#"["the caller defers this gate for one judgment"]"#
        ))
    );
    assert_eq!(gates.get("fis-multi-attach"), None);
}

/// A GD-2 rerun that is a nonempty list faults where the packages project it, ahead of the second
/// read; an empty one projects to null and faults where `image` reads it, behind one second read,
/// so a changed digest there refuses the receipt instead.
#[test]
fn a_gd_2_rerun_that_is_no_object_faults_in_the_packages_or_behind_the_second_read() {
    let planted = planted();
    let nonempty = judgment_of("a GD-2 result with missing beside a rerun that is a nonempty list");
    let full_of = |judgment: &Object| full(judgment, None);
    let (full, owning) = (full_of(nonempty), members(passing("owning")).clone());
    let mut judges = StandIn::new(members(full.get("results").expect("results")).clone());
    let got = ran_with(nonempty, &full, &planted, &mut judges, &mut || {
        panic!("no second read")
    });
    let sentence = "the evidence is no object";
    assert_eq!(got, Err(Refusal::fault(Text::from(sentence))));
    let emptied = "a GD-2 result with missing beside a rerun that is an empty list";
    let judgment = judgment_of(emptied);
    let full = full_of(judgment);
    let mut judges = StandIn::new(members(full.get("results").expect("results")).clone());
    let mut reads = 0;
    let got = ran_with(judgment, &full, &planted, &mut judges, &mut || {
        reads += 1;
        Ok(owning.clone())
    });
    let sentence = "the rerun is no object";
    assert_eq!((got, reads), (Err(Refusal::fault(Text::from(sentence))), 1));
    let changed = replayed(
        row(&format!(
            "{emptied}, under a second read with one digest changed"
        )),
        &planted,
    );
    let sentence = "owning judges ['hardware-lane.py'] changed while the judge ran";
    assert_eq!(changed[0], Err(Refusal::refused(Text::from(sentence))));
}

#[test]
fn a_lane_and_an_acceptance_projection_give_null_for_an_absent_member() {
    let planted = planted();
    let lane = replayed(
        row("a lane result with a revision alone where no item reads the lane"),
        &planted,
    );
    let shown = at(
        lane[0].as_ref().expect("a receipt"),
        &["evidence", "lanes", "[\"workspace\", \"kestrike\"]"],
    );
    let revision = "c".repeat(40);
    let expected =
        format!(r#"{{"receipt_sha256": null, "judge_sha256": null, "revision": "{revision}"}}"#);
    assert_eq!(shown, &parsed(&expected));
    let path = ["evidence", "acceptance", "evidence"];
    let bare = replayed(
        row("an acceptance result whose receipt holds no evidence"),
        &planted,
    );
    assert_eq!(
        at(bare[0].as_ref().expect("a receipt"), &path),
        &Value::Null
    );
    let control = replayed(row(PASSING_ROW), &planted);
    assert_ne!(
        at(control[0].as_ref().expect("a receipt"), &path),
        &Value::Null
    );
    assert_eq!(
        lane_shown(&parsed(r#"{"revision": "r", "other": 1}"#)),
        Ok(parsed(
            r#"{"receipt_sha256": null, "judge_sha256": null, "revision": "r"}"#
        ))
    );
    assert_eq!(
        acceptance_shown(&parsed(r#"{"identity": {"a": 1}, "receipt": {}}"#)),
        Ok(parsed(r#"{"a": 1, "evidence": null}"#))
    );
    for fault in [
        r#"{"receipt": {}}"#,
        r#"{"identity": 1, "receipt": {}}"#,
        r#"{"identity": {}, "receipt": 1}"#,
        r#"{"identity": {}}"#,
    ] {
        let got = acceptance_shown(&parsed(fault)).map_err(|e| e.kind());
        assert_eq!(got, Err(Kind::Fault), "{fault}");
    }
}

#[test]
fn a_null_evidence_directory_is_rerun_as_none() {
    let name = "a null evidence directory";
    let got = replayed(row(name), &planted());
    let rerun = at(
        got[0].as_ref().expect("a receipt"),
        &["evidence", "gamedays", "GD-2", "rerun"],
    );
    let sentence = "the inputs entry names no evidence directory, so no rerun of the game-day judge \
                    confirms the record";
    assert_eq!(
        rerun,
        &parsed(&format!(r#"{{"refused": "{sentence}", "read": {{}}}}"#))
    );
    let calls = shown_calls(items(judgment_of(name).get("calls").expect("calls")));
    assert!(calls.contains(&"rerun null".to_owned()));
    assert!(judgment_of(name).get("faults").is_none());
}

#[test]
fn a_read_that_finds_no_room_inside_a_judge_is_worded_fault_with_an_empty_sentence() {
    let record = format!("{{\"pad\": [{}]}}", vec!["0"; 500_000].join(","));
    let what = Text::from("the game-day judge's record");
    let read = |limit: usize| {
        crate::heap::limited(limit, || {
            crate::recovery_packages::parse(record.as_bytes(), &what)
        })
    };
    let mut judges = StandIn::new(Object::new());
    let missing = called(&mut judges, |_| read(2 << 20)).expect("the evidence fits");
    assert_eq!(
        json::line(&missing),
        r#"{"missing": "refused: Fault: ", "read": {}}"#
    );
    let value = called(&mut judges, |_| read(usize::MAX));
    assert_eq!(value, read(usize::MAX));
}

/// The recorded row lifts the `runbooks` gate over a pinned catalog whose one paging row names
/// `RB-hold-device`, a `VERIFIED` entry at the game-day rung, and leaves `operator-procedures`
/// unresolved. Each judgment here sets the kind `rehearsal` and the source `runbooks` on
/// `runbook-coverage`, drops the row's review of that item, the tenth of its reviews, and runs
/// `judge`. The expected grades are worked by hand from the index entry of the row. A grader that
/// reads the index alone verifies the third judgment, whose catalog names a runbook with no
/// entry, and a lift that reads `runbook:` items alone leaves `runbook-coverage` out of the second.
#[test]
fn judge_grades_runbook_coverage_over_the_pinned_catalog_and_holds_a_lifted_gate_to_it() {
    let name = "test_a_lifted_runbooks_gate_with_operator_procedures_ungraded_is_contradicted";
    let (judgment, planted) = (judgment_of(name), planted());
    let digest = "d".repeat(64);
    let judged_under = |source: &str, supplied: bool, more: &str| {
        let mut full = full(judgment, None);
        let mut edit = |key: &str, steps: String| {
            apply(full.get_mut(key).expect("a member"), &parsed(&steps));
        };
        let sourced = format!(
            r#"[["set", ["items", 24, "kind"], "rehearsal"],
            ["set", ["items", 24, "source"], {source}]]"#
        );
        edit("record", sourced);
        edit("inputs", r#"[["drop", ["reviews", 9]]]"#.to_owned());
        if supplied {
            let record = format!(r#"{{"value": {{"record_sha256": "{digest}"}}}}"#);
            edit(
                "inputs",
                r#"[["set", ["runbooks"], {"RB-hold-device": "rehearsal"}]]"#.to_owned(),
            );
            edit("results", format!(r#"[["set", ["rehearsal"], {record}]]"#));
        }
        if !more.is_empty() {
            let paged = r#"{"id": "hold-device", "severity": "page", "runbook": "RB-hold-device",
                "basis": {"window.reports": "derived"}}"#;
            let catalog = format!(r#"{{"rows": [{paged}, {more}]}}"#);
            let pin = python::hexdigest(catalog.as_bytes());
            let text = json::line(&word(&catalog));
            edit(
                "context.files",
                format!(r#"[["set", ["alarms_sha256"], {text}]]"#),
            );
            edit(
                "record",
                format!(
                    r#"[["set", ["pins", "alarms_sha256"], "{pin}"],
                ["set", ["gates", "runbooks", "lifted"], false]]"#
                ),
            );
        }
        let results = members(full.get("results").expect("results")).clone();
        let owning = members(passing("owning")).clone();
        let mut judges = StandIn::new(results);
        let got = ran_with(judgment, &full, &planted, &mut judges, &mut || {
            Ok(owning.clone())
        });
        let receipt = got.expect("a receipt");
        let item = members(at(&receipt, &["items", "runbook-coverage"])).clone();
        let lift = members(at(&receipt, &["contradicted"]))
            .get("runbooks")
            .cloned();
        (item, lift)
    };
    let judged = |supplied: bool, more: &str| judged_under(r#""runbooks""#, supplied, more);
    let (item, lift) = judged(true, "");
    let identity = parsed(&format!(
        r#"{{"record_sha256": "{digest}", "date": "2026-11-21"}}"#
    ));
    assert_eq!(item.get("grade"), Some(&word("VERIFIED")));
    assert_eq!(
        item.get("reason"),
        Some(&word("runbook RB-hold-device is VERIFIED"))
    );
    assert_eq!(item.get("identity"), Some(&identity));
    assert_eq!(item.get("oldest_rehearsal"), Some(&word("2026-11-21")));
    let one = "gate runbooks is lifted while its items ['operator-procedures'] are unresolved";
    assert_eq!(lift, Some(word(one)));
    let (item, lift) = judged(false, "");
    assert_eq!(item.get("grade"), Some(&word("MISSING")));
    let unsupplied = "no rehearsal record for runbook RB-hold-device";
    assert_eq!(item.get("reason"), Some(&word(unsupplied)));
    let both = "gate runbooks is lifted while its items ['runbook-coverage', \
                'operator-procedures'] are unresolved";
    assert_eq!(lift, Some(word(both)));
    let ticket = r#"{"id": "t-none", "severity": "ticket", "runbook": "RB-none",
        "basis": {"window.reports": "derived"}}"#;
    let (item, lift) = judged(true, ticket);
    assert_eq!(item.get("grade"), Some(&word("MISSING")));
    let uncovered = "alarm t-none names runbook RB-none, which has no index entry";
    assert_eq!(item.get("reason"), Some(&word(uncovered)));
    assert_eq!(lift, None);
    let (item, lift) = judged_under("null", false, "");
    assert_eq!(item.get("grade"), Some(&word("MISSING")));
    assert_eq!(lift, Some(word(both)), "a null source");
}

/// The rehearsal judge's marked fault goes through `supplied` as it came, with no runbook's name and
/// no sentence, where every other fault of that judge becomes a refusal that names the runbook.
#[test]
fn a_marked_fault_of_the_rehearsal_judge_goes_on_as_it_came() {
    let name = Text::from("RB-x");
    let path = Text::from("ev/rehearsal.json");
    let answering = |result: &str| {
        let mut results = Object::new();
        results.insert(path.clone(), parsed(result));
        StandIn::new(results)
    };
    let marked = supplied(&name, &path, &[], &mut answering(r#"{"unfit": true}"#))
        .expect_err("the judge's fault");
    assert!(marked.is_unfit());
    let fault = r#"{"fault": true, "sentence": "no such record"}"#;
    let worded = supplied(&name, &path, &[], &mut answering(fault)).expect_err("the judge's fault");
    assert_eq!(
        (
            worded.kind(),
            worded.is_unfit(),
            worded.sentence().to_string().as_str()
        ),
        (
            Kind::Refused,
            false,
            "the rehearsal record supplied for runbook RB-x does not read: no such record"
        )
    );
}

/// A judge's read whose bytes find no room is evidence as its parse's refused reservation is: the
/// marked fault reads `refused: Fault: ` with nothing behind it, beside the digests of that call's
/// reads.
#[test]
fn a_judges_read_that_finds_no_room_is_evidence_of_a_fault_with_an_empty_sentence() {
    let scratch = crate::paths::tests::Scratch::new("readiness-receipt");
    let path = scratch.0.join("record.json");
    crate::hit_gate::test_support::file(&path, &[b'x'; 64]);
    let what = Text::from("the game-day judge's record");
    let mut judges = StandIn::new(Object::new());
    let missing = called(&mut judges, |_| {
        let opened = fs::File::open(&path).expect("the record opens");
        crate::heap::limited(0, || {
            crate::hit_gate::read_open(opened, &path, crate::hit_gate::Form::Text, &what, None)
        })
        .map(|_| Value::Null)
    })
    .expect("the evidence fits");
    assert_eq!(
        json::line(&missing),
        r#"{"missing": "refused: Fault: ", "read": {}}"#
    );
}

/// `Moving` stands in for the judges in the rows of [`called`]: its `forget` empties `seen`, and
/// each of its judges moves the digests made ahead of the case's limit into `seen` and returns the
/// marked fault. A move asks nothing of the allocator, so every request under a row's limit is one
/// that `called` makes for the evidence.
struct Moving {
    seen: Object,
    read: Option<Object>,
}

impl Moving {
    fn failed(&mut self) -> Result<Value, Refusal> {
        self.seen = self.read.take().expect("one call is made");
        Err(Refusal::unfit())
    }
}

impl Judges for Moving {
    fn lane(&mut self, _: &Text, _: Option<&Text>, _: &Text, _: &Text) -> Result<Value, Refusal> {
        self.failed()
    }

    fn acceptance(&mut self, _: &Text) -> Result<Value, Refusal> {
        self.failed()
    }

    fn hit_gate(&mut self, _: &Text) -> Result<Value, Refusal> {
        self.failed()
    }

    fn fis(&mut self, _: &Text, _: &Value, _: &Text) -> Result<Value, Refusal> {
        self.failed()
    }

    fn gameday(&mut self, _: &Text) -> Result<Value, Refusal> {
        self.failed()
    }

    fn rerun(&mut self, _: Option<&Text>) -> Result<Value, Refusal> {
        self.failed()
    }

    fn rehearsal(&mut self, _: &Text) -> Result<Value, Refusal> {
        self.failed()
    }

    fn forget(&mut self) {
        self.seen = Object::new();
    }

    fn seen(&self) -> &Object {
        &self.seen
    }
}

/// The evidence of a judge that ended in the marked fault, and its copy of the digests that the
/// call read, are built by requests that can fail. The failing call reads five files, the first
/// under a path of 300 bytes. Under a limit of 0, which refuses the first request whatever it
/// asks, and under a limit one byte below each request that is larger than every
/// request ahead of it, `called` returns the marked fault behind that one refused request: the key
/// `missing`, the words, the words again as the kind joins them, the room of the evidence's two
/// members, the room of the five digests and the first path. The key `read`, the other paths and
/// the digests ask no more than a request ahead of them. With no limit the evidence reads as
/// before, with the digests of that call alone.
#[test]
fn the_evidence_of_a_marked_fault_passes_the_mark_on_where_a_request_of_it_finds_no_room() {
    use crate::heap::{limited, refusals};
    let long = "p".repeat(300);
    let read = || {
        let mut read = Object::new();
        for path in [long.as_str(), "b", "c", "d", "e"] {
            read.insert(path, Value::String(Text::from("0".repeat(64))));
        }
        read
    };
    let judges = || {
        let mut stale = Object::new();
        stale.insert("an earlier call's file", Value::Null);
        Moving {
            seen: stale,
            read: Some(read()),
        }
    };
    let member = size_of::<(Text, Value)>();
    let rows = [
        ("the first request", 1),
        ("the key", 8),
        ("the words", 9),
        ("the words with their kind", 18),
        ("the evidence's room", 4 * member),
        ("the room of the digests read", 5 * member),
        ("the first path read", 300),
    ];
    assert!(rows.windows(2).all(|pair| pair[0].1 < pair[1].1));
    for (name, request) in rows {
        let mut judges = judges();
        let (evidence, refused) = limited(request - 1, || {
            refusals(|| called(&mut judges, |judges| judges.rerun(None)))
        });
        assert!(evidence.is_err_and(|fault| fault.is_unfit()), "{name}");
        assert_eq!(refused, 1, "{name}: refused requests");
    }
    let evidence = called(&mut judges(), |judges| judges.rerun(None)).expect("it fits");
    let mut wanted = Object::new();
    wanted.insert("missing", Value::String(Text::from("refused: Fault: ")));
    wanted.insert("read", Value::Object(read()));
    assert_eq!(json::line(&evidence), json::line(&Value::Object(wanted)));
}
