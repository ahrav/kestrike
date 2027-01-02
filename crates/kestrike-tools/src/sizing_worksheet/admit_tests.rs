//! The cases hold `admit` to the rows of `admit_recorded.json`, each the script's value, conditions or
//! fault for one arrangement of the recorded frame, inputs, receipt, values and scenario. Each row applies
//! its edits to those documents, writes the evidence files into a scratch directory of its own and names
//! them by `@` and the file's name, and calls `admit` once for each of its calls in one context.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::LazyLock;

use super::{Context, admit};
use crate::heap::limited;
use crate::hit_gate::test_support::UNFIT_LIMIT;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::evidence_problem;
use crate::measurement_frame::test_support::{Opens, counts, padded_key};
use crate::paths::tests::Scratch;
use crate::sizing_worksheet::receipt_shape;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("admit_recorded.json")).expect("the recorded document is JSON") {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn plain(value: &Value) -> &str {
    text(value).to_str().expect("an ASCII text")
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(member(&RECORDED, "rows")).iter().map(object)
}

fn row(id: &str) -> &'static Object {
    rows()
        .find(|row| plain(member(row, "row")) == id)
        .unwrap_or_else(|| panic!("a recorded row {id}"))
}

fn line(row: &Object) -> &str {
    plain(member(row, "line"))
}

/// The recorded documents with a row's edits applied.
struct Documents {
    frame: Value,
    inputs: Value,
    receipt: Value,
    values: Value,
    scenario: Value,
}

impl Documents {
    fn of(row: &Object) -> Self {
        let mut documents = Self {
            frame: member(&RECORDED, "frame").clone(),
            inputs: member(&RECORDED, "inputs").clone(),
            receipt: member(&RECORDED, "receipt").clone(),
            values: member(&RECORDED, "values").clone(),
            scenario: member(&RECORDED, "scenario").clone(),
        };
        for edit in array(member(row, "edits")) {
            documents.apply(object(edit));
        }
        documents
    }

    fn target(&mut self, name: &str) -> &mut Value {
        match name {
            "frame" => &mut self.frame,
            "inputs" => &mut self.inputs,
            "receipt" => &mut self.receipt,
            "values" => &mut self.values,
            "scenario" => &mut self.scenario,
            other => panic!("no document {other}"),
        }
    }

    fn holder<'p>(&mut self, path: &'p [Value]) -> (&mut Value, &'p Value) {
        let (last, steps) = path.split_last().expect("a path names a member");
        let (first, steps) = steps.split_first().expect("a path names a document");
        let mut holder = self.target(plain(first));
        for step in steps {
            holder = match (holder, step) {
                (Value::Object(object), Value::String(key)) => object
                    .get_mut(key.to_str().expect("an ASCII key"))
                    .expect("the path's member stands"),
                (Value::Array(items), Value::Integer(at)) => {
                    &mut items[at.to_string().parse::<usize>().expect("an index")]
                }
                (holder, step) => panic!("{step:?} names no member of {holder:?}"),
            };
        }
        (holder, last)
    }

    fn put(&mut self, path: &[Value], value: Value) {
        match self.holder(path) {
            (Value::Object(object), Value::String(key)) => object.insert(key.clone(), value),
            (Value::Array(items), Value::Integer(at)) => {
                items[at.to_string().parse::<usize>().expect("an index")] = value;
            }
            (holder, last) => panic!("{last:?} names no member of {holder:?}"),
        }
    }

    fn apply(&mut self, edit: &Object) {
        if let Some(path) = edit.get("set") {
            self.put(array(path), member(edit, "to").clone());
        } else if let Some(path) = edit.get("delete") {
            match self.holder(array(path)) {
                (Value::Object(object), Value::String(key)) => {
                    object
                        .remove(key.to_str().expect("an ASCII key"))
                        .expect("the deleted member stands");
                }
                (holder, last) => panic!("{last:?} names no member of {holder:?}"),
            }
        } else {
            let source = array(member(edit, "from"));
            let (holder, last) = self.holder(source);
            let copied = object(holder)
                .get_text(text(last))
                .expect("the copied member stands")
                .clone();
            self.put(array(member(edit, "copy")), copied);
        }
    }
}

/// `Files` is one row's scratch directory and the prefix that stands for `@` in its paths.
struct Files {
    scratch: Scratch,
    prefix: String,
}

impl Files {
    fn new() -> Self {
        let scratch = Scratch::new("sizing-admit");
        let prefix = format!(
            "{}/",
            scratch
                .0
                .to_str()
                .expect("TMPDIR and the scratch path are UTF-8")
        );
        assert_eq!(
            Text::from(prefix.as_str()).repr().to_string(),
            format!("'{prefix}'"),
            "TMPDIR holds a character that repr escapes, so a sentence's path keeps no `@` form"
        );
        let files = Self { scratch, prefix };
        for (name, content) in object(member(&RECORDED, "files")).iter() {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(files.scratch.0.join(name.to_string()))
                .expect("the evidence file is created");
            file.write_all(plain(content).as_bytes())
                .expect("the evidence file is written");
        }
        files
    }

    fn rewrite(&self, files: &Object) {
        for (name, content) in files.iter() {
            std::fs::write(self.scratch.0.join(name.to_string()), plain(content))
                .expect("the evidence file is rewritten");
        }
    }

    fn localized(&self, value: &Value) -> Value {
        match value {
            Value::String(path) => match path.to_str().and_then(|path| path.strip_prefix('@')) {
                Some(name) => Value::String(Text::from(format!("{}{name}", self.prefix))),
                None => value.clone(),
            },
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.localized(item)).collect())
            }
            Value::Object(members) => {
                let mut localized = Object::new();
                for (key, member) in members.iter() {
                    localized.insert(key.clone(), self.localized(member));
                }
                Value::Object(localized)
            }
            _ => value.clone(),
        }
    }

    fn scrubbed(&self, sentence: &Text) -> Text {
        sentence.replace(&Text::from(self.prefix.as_str()), &Text::from("@"))
    }
}

/// `Outcome` is one call's value or `None` with its sentences, or its refusal's kind.
type Outcome = Result<(Option<Value>, Vec<Text>), Kind>;

fn run(row: &Object) -> Vec<Outcome> {
    outcomes(refusals(row))
}

fn outcomes(results: Vec<Result<super::Admitted, crate::hit_gate::Refusal>>) -> Vec<Outcome> {
    results
        .into_iter()
        .map(|outcome| outcome.map_err(|refusal| refusal.kind()))
        .collect()
}

fn refusals(row: &Object) -> Vec<Result<super::Admitted, crate::hit_gate::Refusal>> {
    calls_in(row, &Documents::of(row), &Files::new())
}

fn calls_in(
    row: &Object,
    documents: &Documents,
    files: &Files,
) -> Vec<Result<super::Admitted, crate::hit_gate::Refusal>> {
    let context = object(member(row, "context"));
    let receipt = match member(context, "problem") {
        Value::Null => Ok(object(&documents.receipt)),
        problem => Err(text(problem).clone()),
    };
    let calibration = match member(context, "calibration") {
        Value::Null => None,
        sentence => Some(text(sentence).clone()),
    };
    let values = files.localized(&documents.values);
    let mut context = Context::new(
        &documents.frame,
        object(&documents.inputs),
        &values,
        receipt,
        calibration,
    );
    array(member(row, "calls"))
        .iter()
        .map(object)
        .map(|call| {
            if let Some(rewrite) = call.get("rewrite") {
                files.rewrite(object(rewrite));
            }
            let name = text(member(call, "name"));
            let entry = object(&documents.inputs)
                .get_text(name)
                .expect("the call names an input");
            admit(name, entry, &documents.scenario, &mut context).map(|(value, conditions)| {
                (
                    value,
                    conditions
                        .iter()
                        .map(|sentence| files.scrubbed(sentence))
                        .collect(),
                )
            })
        })
        .collect()
}

fn recorded(outcome: &Value) -> Outcome {
    let outcome = object(outcome);
    if outcome.get("fault").is_some() {
        return Err(Kind::Fault);
    }
    let value = match member(outcome, "value") {
        Value::Null => None,
        value => Some(value.clone()),
    };
    let conditions = array(member(outcome, "conditions"))
        .iter()
        .map(|sentence| text(sentence).clone());
    Ok((value, conditions.collect()))
}

fn expected(row: &Object) -> Vec<Outcome> {
    let script: Vec<Outcome> = array(member(row, "script")).iter().map(recorded).collect();
    let Some(library) = row.get("library") else {
        return script;
    };
    let id = plain(member(row, "row"));
    assert!(
        row.get("differs")
            .is_some_and(|line| !plain(line).is_empty()),
        "row {id} holds a library outcome and names no stated difference"
    );
    let library: Vec<Outcome> = array(library).iter().map(recorded).collect();
    assert_ne!(library, script, "row {id}");
    if plain(member(row, "differs")) == "644" {
        let read: Vec<Outcome> = script.iter().map(reader_form).collect();
        assert_eq!(library, read, "row {id}");
    }
    library
}

/// `reader_form` writes each sentence's `[Errno N] <reason>: '<path>'` tail as `<reason>`.
fn reader_form(outcome: &Outcome) -> Outcome {
    let tail = |sentence: &str| {
        let (head, rest) = sentence.split_once("[Errno ")?;
        let (reason, _) = rest.split_once("] ")?.1.rsplit_once(": '")?;
        Some(format!("{head}{reason}"))
    };
    outcome.clone().map(|(value, conditions)| {
        let conditions = conditions
            .into_iter()
            .map(|sentence| tail(&sentence.to_string()).map_or(sentence, Text::from));
        (value, conditions.collect())
    })
}

#[test]
fn a_library_outcome_at_644_that_changes_more_than_the_reader_s_tail_is_refused() {
    let absent = row("644-absent");
    assert_eq!(run(absent), expected(absent));
    let mut moved = absent.clone();
    let mut library = array(member(&moved, "library")).to_vec();
    let Value::Object(outcome) = &mut library[0] else {
        panic!("a library outcome is an object");
    };
    let sentence = plain(&array(member(outcome, "conditions"))[0]).replace("@absent", "@other");
    outcome.insert(
        "conditions",
        Value::Array(vec![Value::String(Text::from(sentence))]),
    );
    moved.insert("library", Value::Array(library));
    assert!(std::panic::catch_unwind(|| expected(&moved)).is_err());
}

#[test]
fn a_library_outcome_without_a_stated_difference_is_refused() {
    let mut unmarked = row("590-past-digits").clone();
    unmarked.remove("differs");
    assert!(std::panic::catch_unwind(|| expected(&unmarked)).is_err());
    let mut alike = row("590-past-digits").clone();
    alike.insert("library", member(&alike, "script").clone());
    assert!(std::panic::catch_unwind(|| expected(&alike)).is_err());
    assert_eq!(expected(row("590-past-digits")), vec![Err(Kind::Fault)]);
}

#[test]
fn each_recorded_row_gives_the_script_s_value_conditions_or_fault() {
    let mut count = 0;
    for row in rows() {
        assert_eq!(run(row), expected(row), "row {}", plain(member(row, "row")));
        count += 1;
    }
    assert_eq!(count, 201);
}

/// For a row with a null `context.problem`, `shape_marked` checks that `unshaped: true` marks exactly the
/// receipts that fail `receipt_shape`; a non-null `context.problem` makes it return `true`.
fn shape_marked(row: &Object) -> bool {
    *member(context(row), "problem") != Value::Null
        || receipt_shape(object(&Documents::of(row).receipt))
            != matches!(row.get("unshaped"), Some(Value::Bool(true)))
}

#[test]
fn a_row_is_marked_unshaped_exactly_where_its_receipt_fails_the_shape_test() {
    for row in rows() {
        assert!(shape_marked(row), "row {}", plain(member(row, "row")));
    }
    let mut marked = row("measured").clone();
    marked.insert("unshaped", Value::Bool(true));
    assert!(!shape_marked(&marked));
    let mut unmarked = row("fault-cells-list").clone();
    unmarked.remove("unshaped");
    assert!(!shape_marked(&unmarked));
}

#[test]
fn each_row_differs_from_its_control_in_one_member() {
    for row in rows() {
        if let Some(control) = row.get("control") {
            let id = plain(member(row, "row"));
            assert!(
                differs_in_one_member(row, self::row(plain(control))),
                "{id}"
            );
        }
    }
}

#[test]
fn a_condition_that_another_kind_reads_leaves_the_outcome_as_it_stands() {
    for (id, control) in [
        ("structural-problem", "structural"),
        ("envelope-problem", "envelope"),
        ("owner-problem", "owner"),
        ("578-problem", "578"),
        ("measured-calibration", "measured"),
        ("calibrated-598", "calibrated"),
        ("calibration-empty", "calibrated"),
    ] {
        let (row, control) = (row(id), row(control));
        assert!(differs_in_one_member(row, control), "{id}");
        let outcome = run(row);
        assert_eq!(outcome, run(control), "{id}");
        assert_eq!(outcome, expected(row), "{id}");
    }
}

#[test]
fn each_row_of_a_stated_difference_holds_the_script_s_outcome_beside_the_library_s() {
    let mut classes: Vec<&str> = rows()
        .filter(|row| row.get("differs").is_some())
        .map(|row| {
            assert_ne!(
                expected(row),
                array(member(row, "script"))
                    .iter()
                    .map(recorded)
                    .collect::<Vec<_>>()
            );
            assert_eq!(run(row), expected(row), "{}", plain(member(row, "row")));
            plain(member(row, "differs"))
        })
        .collect();
    classes.sort_unstable();
    assert_eq!(classes, ["590", "644", "644"]);
    let past = row("590-past-digits");
    assert!(matches!(
        recorded(&array(member(past, "script"))[0]),
        Ok((Some(Value::Float(_)), _))
    ));
    assert_eq!(run(past), vec![Err(Kind::Fault)]);
}

/// `one_more` holds where removing one item of `longer` leaves `shorter`.
fn one_more(longer: &[Value], shorter: &[Value]) -> bool {
    longer.len() == shorter.len() + 1
        && (0..longer.len())
            .any(|at| longer[..at] == shorter[..at] && longer[at + 1..] == shorter[at..])
}

fn one_edit(left: &[Value], right: &[Value]) -> bool {
    let changed = || {
        let places: Vec<_> = left
            .iter()
            .zip(right)
            .filter(|(one, other)| one != other)
            .collect();
        matches!(&places[..], [(one, other)]
            if object(one).get("set").is_some() && object(one).get("set") == object(other).get("set"))
    };
    one_more(left, right) || one_more(right, left) || (left.len() == right.len() && changed())
}

fn edits(row: &Object) -> &[Value] {
    array(member(row, "edits"))
}

fn calls(row: &Object) -> &Value {
    member(row, "calls")
}

fn context(row: &Object) -> &Object {
    object(member(row, "context"))
}

/// `differs_in_one_member` holds where a row and its control differ in exactly one of: one edit, one
/// context field (`problem` or `calibration`), or the `calls` value.
fn differs_in_one_member(row: &Object, control: &Object) -> bool {
    let contexts = ["problem", "calibration"]
        .iter()
        .filter(|key| member(context(row), key) != member(context(control), key))
        .count();
    let same_edits = edits(row) == edits(control);
    let same_calls = calls(row) == calls(control);
    (one_edit(edits(row), edits(control)) && contexts == 0 && same_calls)
        || (same_edits && contexts == 1 && same_calls)
        || (same_edits && contexts == 0 && !same_calls)
}

const REASONS: [&str; 20] = [
    "572", "575", "578", "581", "586", "589", "592", "598", "601", "606", "608", "612", "615",
    "617", "620", "625", "627", "631", "637", "644",
];

#[test]
fn each_reason_fires_alone_beside_an_admitted_control_that_differs_in_one_member() {
    for reason in REASONS {
        let alone = rows().filter(|row| line(row) == reason).any(|row| {
            let Some(control) = row.get("control") else {
                return false;
            };
            let control = self::row(plain(control));
            line(control) == "admitted"
                && differs_in_one_member(row, control)
                && run(row).last().is_some_and(
                    |outcome| matches!(outcome, Ok((None, reasons)) if reasons.len() == 1),
                )
                && run(control)
                    .last()
                    .is_some_and(|outcome| matches!(outcome, Ok((Some(_), _))))
        });
        assert!(alone, "reason {reason}");
    }
}

#[test]
fn a_control_that_differs_in_more_than_one_member_is_refused() {
    let measured = row("measured");
    for (row, control) in [
        ("620-before-625", "measured"),
        ("608-before-612", "1000-10"),
        ("586-before-589", "calibrated"),
    ] {
        assert!(
            !differs_in_one_member(self::row(row), self::row(control)),
            "{row} against {control}"
        );
    }
    assert!(differs_in_one_member(row("620"), measured));
    assert!(!differs_in_one_member(measured, measured));
}

#[test]
fn a_row_that_breaks_two_neighbouring_tests_gives_the_earlier() {
    let pairs = [
        ("598-before-601", "598", "601"),
        ("601-before-606", "601", "606"),
        ("606-before-608", "606", "608"),
        ("608-before-612", "608", "612"),
        ("615-before-617", "615", "617"),
        ("617-before-620", "617", "620"),
        ("620-before-625", "620", "625"),
        ("625-before-627", "625", "627"),
        ("627-before-631", "627", "631"),
        ("631-before-637", "631", "637"),
        ("637-before-644", "637", "644"),
        ("586-before-589", "586", "589"),
        ("581-before-598", "581", "598"),
        ("612-before-615", "612", "615"),
        ("637-first", "637", "637"),
    ];
    for (id, earlier, later) in pairs {
        let row = row(id);
        assert_eq!(line(row), earlier, "{id}");
        let control = self::row(plain(member(row, "control")));
        assert_eq!(line(control), later, "{id}");
        assert!(differs_in_one_member(row, control), "{id}");
        let outcome = run(row);
        assert_eq!(outcome, expected(row), "{id}");
        assert_ne!(outcome, run(control), "{id}");
    }
}

#[test]
fn a_reason_fires_ahead_of_a_member_that_a_later_line_reads_and_that_is_missing() {
    for (id, reason, at) in [
        ("598-before-fault-629", "598", "629"),
        ("620-before-fault-621", "620", "621"),
        ("625-before-fault-626", "625", "626"),
        ("644-before-fault-645", "644", "645"),
        ("598-before-fault-599", "598", "599"),
        ("601-p75", "601", "603"),
        ("637-before-fault-635", "637", "635"),
    ] {
        let row = row(id);
        assert_eq!(line(row), reason, "{id}");
        let control = self::row(plain(member(row, "control")));
        assert_eq!(plain(member(control, "at")), at, "{id}");
        assert!(differs_in_one_member(row, control), "{id}");
        assert!(matches!(run(row).last(), Some(Ok((None, _)))), "{id}");
        assert_eq!(run(control), vec![Err(Kind::Fault)], "{id}");
    }
    assert_eq!(line(row("627-before-fault-629")), "627");
}

#[test]
fn a_receipt_note_stands_only_beside_an_admitted_measured_or_calibrated_value() {
    let noted = |outcome: &Outcome| {
        matches!(outcome, Ok((_, conditions))
            if conditions.iter().any(|sentence| sentence.to_string().contains(" control notes")))
    };
    for (id, control) in [
        ("625-noted", "conditions"),
        ("592-noted", "calibrated-label"),
    ] {
        let (row, control) = (row(id), row(control));
        assert!(differs_in_one_member(row, control), "{id}");
        let outcome = run(row);
        assert_eq!(outcome, expected(row), "{id}");
        assert!(
            matches!(&outcome[..], [Ok((None, reasons))] if reasons.len() == 1),
            "{id}"
        );
        assert!(!noted(&outcome[0]), "{id}");
        assert!(noted(&run(control)[0]), "{id}");
    }
    let owner = run(row("owner-noted"));
    assert_eq!(owner, run(row("owner")));
    assert!(!noted(&owner[0]));
}

#[test]
fn a_context_reads_one_reference_once_and_a_fresh_context_reads_it_again() {
    for (first, fresh, admits) in [
        ("table-once", "table-fresh", true),
        ("table-problem-kept", "table-problem-fresh", false),
    ] {
        let (first, fresh) = (row(first), row(fresh));
        assert_eq!(edits(first), edits(fresh));
        assert!(differs_in_one_member(fresh, first));
        let documents = Documents::of(first);
        let files = Files::new();
        let kept = outcomes(calls_in(first, &documents, &files));
        assert_eq!(kept, expected(first));
        assert!(
            kept.iter()
                .all(|outcome| matches!(outcome, Ok((value, _)) if value.is_some() == admits))
        );
        let again = outcomes(calls_in(fresh, &documents, &files));
        assert_eq!(again, expected(fresh));
        match &again[..] {
            [Ok((None, reasons))] => assert!(admits && reasons.len() == 1),
            [Ok((Some(_), _))] => assert!(!admits),
            other => panic!("one outcome, not {other:?}"),
        }
    }
}

#[test]
fn a_context_opens_a_reference_s_file_once_and_a_fresh_context_opens_it_again() {
    let documents = Documents::of(row("table-once"));
    let files = Files::new();
    let values = files.localized(&documents.values);
    let receipt = object(&documents.receipt);
    let inputs = object(&documents.inputs);
    let admitted = |context: &mut Context<'_>, name: &str| {
        let name = Text::from(name);
        let entry = inputs
            .get_text(&name)
            .expect("the worksheet holds the input");
        matches!(
            admit(&name, entry, &documents.scenario, context),
            Ok((Some(_), _))
        )
    };
    let mut opens = Opens::own(&files.scratch.0);
    let mut context = Context::new(&documents.frame, inputs, &values, Ok(receipt), None);
    assert!(admitted(&mut context, "detection"));
    assert_eq!(opens.counted(), counts(&[("detection", 1)]));
    assert!(admitted(&mut context, "authority"));
    assert_eq!(opens.counted(), counts(&[]));
    let mut fresh = Context::new(&documents.frame, inputs, &values, Ok(receipt), None);
    assert!(admitted(&mut fresh, "authority"));
    assert_eq!(opens.counted(), counts(&[("detection", 1)]));
}

#[test]
fn a_reference_whose_read_faulted_is_read_again_in_the_same_context() {
    let measured = row("measured");
    let mut documents = Documents::of(measured);
    let path = json::parse(r#"["values", "detection", 0, "evidence", "path"]"#).expect("a path");
    documents.put(array(&path), Value::String(Text::from("@link")));
    let files = Files::new();
    let link = files.scratch.0.join("link");
    std::os::unix::fs::symlink("/proc/self/mem", &link).expect("the link is made");
    let values = files.localized(&documents.values);
    let mut context = Context::new(
        &documents.frame,
        object(&documents.inputs),
        &values,
        Ok(object(&documents.receipt)),
        None,
    );
    let name = Text::from("detection");
    let entry = object(&documents.inputs)
        .get("detection")
        .expect("the worksheet holds detection");
    let first = admit(&name, entry, &documents.scenario, &mut context);
    assert!(
        matches!(&first, Err(refusal) if refusal.kind() == Kind::Fault),
        "{first:?}"
    );
    std::fs::remove_file(&link).expect("the link is removed");
    let content = plain(member(object(member(&RECORDED, "files")), "detection"));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&link)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .expect("the evidence file is written in the link's place");
    let second = admit(&name, entry, &documents.scenario, &mut context);
    assert_eq!(outcomes(vec![second]), expected(measured));
}

fn detection_key() -> &'static str {
    let values = object(member(&RECORDED, "values"));
    plain(member(
        object(&array(member(values, "detection"))[0]),
        "cell",
    ))
}

#[test]
fn a_read_that_faults_names_the_input_and_faults_again_in_the_same_context() {
    let mut documents = Documents::of(row("measured"));
    let path = json::parse(r#"["values", "detection", 0, "evidence", "path"]"#).expect("a path");
    documents.put(array(&path), Value::String(Text::from("/proc/self/mem")));
    let mut context = Context::new(
        &documents.frame,
        object(&documents.inputs),
        &documents.values,
        Ok(object(&documents.receipt)),
        None,
    );
    let name = Text::from("detection");
    let entry = object(&documents.inputs)
        .get("detection")
        .expect("the worksheet holds detection");
    let reference = member(
        object(&array(member(object(&documents.values), "detection"))[0]),
        "evidence",
    );
    let reader = evidence_problem(reference, &Text::from("evidence")).expect_err("the read faults");
    let sentence = format!("sizing input 'detection': {}", reader.sentence());
    for _ in 0..2 {
        let refusal =
            admit(&name, entry, &documents.scenario, &mut context).expect_err("the read faults");
        assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
        assert_eq!(refusal.sentence().to_string(), sentence);
    }
}

/// A measured value whose evidence file finds no room for its bytes is a fault of its input that
/// answers for the refused reservation: the input's name stands ahead of the reader's sentence,
/// and the fault under that name is still one of a refused reservation, which a fault worded anew
/// at the input would not be. The file is blanks past the limit, which grants every other request
/// of the admission.
#[test]
fn an_evidence_file_that_finds_no_room_is_a_fault_of_its_input_for_the_refused_reservation() {
    const WORDS: usize = 1 << 20;
    let scratch = Scratch::new("sizing-admit-no-room");
    let file = scratch.0.join("evidence");
    std::fs::write(&file, vec![b' '; 2 * WORDS]).expect("the evidence is written");
    let shown = file.to_str().expect("a scratch path is UTF-8");
    let mut documents = Documents::of(row("measured"));
    let path = json::parse(r#"["values", "detection", 0, "evidence", "path"]"#).expect("a path");
    documents.put(array(&path), Value::String(Text::from(shown)));
    let mut context = Context::new(
        &documents.frame,
        object(&documents.inputs),
        &documents.values,
        Ok(object(&documents.receipt)),
        None,
    );
    let name = Text::from("detection");
    let entry = object(&documents.inputs)
        .get("detection")
        .expect("the worksheet holds detection");
    let refusal = limited(WORDS, || {
        admit(&name, entry, &documents.scenario, &mut context)
    })
    .expect_err("the evidence finds no room");
    assert_eq!(
        (refusal.kind(), refusal.found_no_room(), refusal.to_string()),
        (
            Kind::Fault,
            true,
            format!(
                "sizing input 'detection': evidence {} cannot be read: the bytes do not fit in \
                 memory",
                Text::from(shown).repr()
            )
        )
    );
}

/// The decode of a measured value's cell key that finds no room is the marked refusal of `admit`,
/// with no sentence and so no name of the input, where an empty map in its place would give a
/// missing value. The recorded value is admitted under the limit, so the limit alone refuses
/// nothing of this admission. With its cell copied in the receipt under a key padded past the
/// limit, the value is admitted with room, with the recorded value and conditions, and refused
/// under the limit.
#[test]
fn a_cell_key_that_finds_no_room_is_refused_with_no_sentence_and_no_missing_value() {
    let measured = row("measured");
    let plain = Documents::of(measured);
    let mut padded = Documents::of(measured);
    let key = padded_key(detection_key());
    let Value::Object(receipt) = &mut padded.receipt else {
        panic!("the recorded receipt is an object");
    };
    let Some(Value::Object(cells)) = receipt.get_mut("cells") else {
        panic!("the recorded receipt holds its cells");
    };
    let cell = member(cells, detection_key()).clone();
    cells.insert(key.as_str(), cell);
    let path = json::parse(r#"["values", "detection", 0, "cell"]"#).expect("a path");
    padded.put(array(&path), Value::String(Text::from(key)));
    let files = Files::new();
    let name = Text::from("detection");
    let admitted = |documents: &Documents, limit: usize| {
        let values = files.localized(&documents.values);
        let mut context = Context::new(
            &documents.frame,
            object(&documents.inputs),
            &values,
            Ok(object(&documents.receipt)),
            None,
        );
        let entry = object(&documents.inputs)
            .get("detection")
            .expect("the worksheet holds detection");
        limited(limit, || {
            admit(&name, entry, &documents.scenario, &mut context)
        })
    };
    assert!(
        outcomes(vec![admitted(&plain, UNFIT_LIMIT)]) == expected(measured),
        "the recorded value is admitted under the limit"
    );
    assert!(
        outcomes(vec![admitted(&padded, usize::MAX)]) == expected(measured),
        "with room the padded key admits the recorded value and conditions"
    );
    match admitted(&padded, UNFIT_LIMIT) {
        Err(refusal) => assert!(
            refusal == Refusal::unfit(),
            "the refusal is the marked fault with no sentence"
        ),
        Ok(_) => panic!("an outcome where the key's decode finds no room"),
    }
}

#[test]
fn a_fault_row_of_each_line_gives_a_fault_that_names_the_input() {
    let mut lines: Vec<&str> = rows()
        .filter(|row| line(row) == "fault")
        .map(|row| {
            let id = plain(member(row, "row"));
            let name = text(member(object(&array(member(row, "calls"))[0]), "name"));
            let prefix = format!("sizing input {}: ", name.repr());
            match &refusals(row)[..] {
                [Err(refusal)] => {
                    assert_eq!(refusal.kind(), Kind::Fault, "{id}");
                    assert!(
                        refusal.sentence().to_string().starts_with(&prefix),
                        "{id}: {refusal}"
                    );
                }
                other => panic!("{id} gives a fault, not {other:?}"),
            }
            row.get("at").map_or("cycle", plain)
        })
        .collect();
    lines.sort_unstable();
    lines.dedup();
    assert_eq!(
        lines,
        [
            "571", "587", "590", "599", "602", "603", "610", "621", "622", "626", "629", "635",
            "645", "cycle"
        ]
    );
    let documents = Documents::of(row("fault-629"));
    let values = Value::Object(Object::new());
    let mut context = Context::new(
        &documents.frame,
        object(&documents.inputs),
        &values,
        Ok(object(&documents.receipt)),
        None,
    );
    let name = Text::from("e_max");
    let entry = object(&documents.inputs)
        .get("e_max")
        .expect("the worksheet holds e_max");
    let refusal = admit(&name, entry, &documents.scenario, &mut context)
        .expect_err("the frame holds no envelope");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence().to_string(),
        "sizing input 'e_max': the frame holds no envelope"
    );
}

#[test]
fn each_fault_of_a_value_list_or_of_evidence_kinds_gives_its_own_sentence() {
    for (id, what) in [
        ("fault-599-after-two", "a value holds no statistic"),
        ("fault-599-object", "a value is no object"),
        (
            "fault-599-null",
            "the inputs file's values of the input are not iterable",
        ),
        (
            "fault-602",
            "the inputs file holds several values at the quantile",
        ),
    ] {
        match &refusals(row(id))[..] {
            [Err(refusal)] => assert_eq!(
                refusal.sentence().to_string(),
                format!("sizing input 'detection': {what}"),
                "{id}"
            ),
            other => panic!("{id} gives a fault, not {other:?}"),
        }
    }
    let kinds = json::parse(r#"["inputs", "detection", "evidence"]"#).expect("a path");
    for (admits, what) in [
        ("5", "the input's evidence kinds are not iterable"),
        ("[1]", "the input's evidence kinds are no texts"),
    ] {
        let row = row("625-evidence");
        let mut documents = Documents::of(row);
        documents.put(array(&kinds), json::parse(admits).expect("a value"));
        match &calls_in(row, &documents, &Files::new())[..] {
            [Err(refusal)] => assert_eq!(
                refusal.sentence().to_string(),
                format!("sizing input 'detection': {what}"),
                "{admits}"
            ),
            other => panic!("{admits} gives a fault, not {other:?}"),
        }
    }
}

fn provenance(document: &Object) -> Result<(), String> {
    let Some((key, Value::Object(recorded))) = document.iter().next() else {
        return Err("a first member that is an object".to_owned());
    };
    if *key != "recorded" {
        return Err("a first member named recorded".to_owned());
    }
    for field in [
        "commit",
        "python",
        "machine",
        "measurement_frame_sha256",
        "command",
    ] {
        match recorded.get(field) {
            Some(Value::String(value)) if !value.is_empty() => {}
            _ => return Err(field.to_owned()),
        }
    }
    let hexadecimal = |field: &str, length: usize| {
        let value = plain(member(recorded, field));
        value.len() == length
            && value
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    if !hexadecimal("commit", 40) {
        return Err("commit".to_owned());
    }
    if !hexadecimal("measurement_frame_sha256", 64) {
        return Err("measurement_frame_sha256".to_owned());
    }
    match recorded.get("libc") {
        Some(Value::Array(release))
            if release.len() == 2
                && release
                    .iter()
                    .all(|part| matches!(part, Value::String(part) if !part.is_empty())) =>
        {
            Ok(())
        }
        _ => Err("libc".to_owned()),
    }
}

#[test]
fn the_recorded_document_names_its_commit_interpreter_frame_digest_and_command() {
    assert_eq!(provenance(&RECORDED), Ok(()));
    let recorded = object(member(&RECORDED, "recorded"));
    assert_eq!(plain(member(recorded, "python")), "3.9.25");
    for field in [
        "commit",
        "python",
        "machine",
        "libc",
        "measurement_frame_sha256",
        "command",
    ] {
        let mut kept = recorded.clone();
        kept.remove(field);
        let mut document = Object::new();
        document.insert("recorded", Value::Object(kept));
        assert!(provenance(&document).is_err(), "a document without {field}");
    }
    for (field, value) in [("commit", "77824f49"), ("measurement_frame_sha256", "ab")] {
        let mut changed = recorded.clone();
        changed.insert(field, Value::String(Text::from(value)));
        let mut document = Object::new();
        document.insert("recorded", Value::Object(changed));
        assert!(
            provenance(&document).is_err(),
            "a document with a short {field}"
        );
    }
    let mut late = Object::new();
    late.insert("rows", Value::Array(Vec::new()));
    late.insert("recorded", Value::Object(recorded.clone()));
    assert!(
        provenance(&late).is_err(),
        "a document whose first member is no record"
    );
}

/// `chained` copies `detection` into measured inputs `m0` to `m<levels>`. Each measurement has `value`
/// 4194304.0.
fn chained(levels: usize, branches: usize) -> Documents {
    let mut documents = Documents::of(row("measured"));
    documents.put(
        &[
            "receipt",
            "cells",
            detection_key(),
            "header",
            "platform_row",
        ]
        .map(|step| Value::String(Text::from(step))),
        Value::Float(4194304.0),
    );
    let base = object(&documents.inputs)
        .get("detection")
        .expect("the worksheet holds detection")
        .clone();
    let value = array(
        object(&documents.values)
            .get("detection")
            .expect("the values hold detection"),
    )[0]
    .clone();
    let (Value::Object(inputs), Value::Object(values)) =
        (&mut documents.inputs, &mut documents.values)
    else {
        panic!("the inputs and values are objects");
    };
    for at in 0..=levels {
        let mut entry = object(&base).clone();
        if at < levels {
            let next = Value::String(Text::from(format!("m{}", at + 1)));
            let mut members = Object::new();
            for key in ["objects_measured", "platform_row"]
                .into_iter()
                .take(branches)
            {
                members.insert(key, next.clone());
            }
            entry.insert("at", Value::Object(members));
        }
        inputs.insert(format!("m{at}"), Value::Object(entry));
        let mut measured = object(&value).clone();
        measured.insert("value", Value::Float(4194304.0));
        values.insert(
            format!("m{at}"),
            Value::Array(vec![Value::Object(measured)]),
        );
    }
    documents
}

fn tree(level: usize, levels: usize, branches: usize) -> Vec<Text> {
    let Ok((_, own)) = &expected(row("measured"))[0] else {
        panic!("the recorded row measured admits");
    };
    let mut conditions: Vec<Text> = own
        .iter()
        .map(|sentence| {
            let sentence = sentence.to_string();
            let rest = sentence
                .strip_prefix("detection: ")
                .expect("a condition names its input");
            Text::from(format!("m{level}: {rest}"))
        })
        .collect();
    if level < levels {
        for _ in 0..branches {
            conditions.extend(tree(level + 1, levels, branches));
        }
    }
    conditions
}

#[test]
fn a_call_follows_max_at_inputs_at_inputs_and_faults_past_them() {
    assert_eq!(super::MAX_AT_INPUTS, 64);
    let files = Files::new();
    let admitted_all = |documents: &Documents, names: &[&str]| {
        let values = files.localized(&documents.values);
        let mut context = Context::new(
            &documents.frame,
            object(&documents.inputs),
            &values,
            Ok(object(&documents.receipt)),
            None,
        );
        names
            .iter()
            .map(|name| {
                let entry = object(&documents.inputs)
                    .get(name)
                    .expect("the chain holds the input");
                admit(&Text::from(*name), entry, &documents.scenario, &mut context)
                    .map_err(|refusal| (refusal.kind(), refusal.sentence().to_string()))
            })
            .collect::<Vec<_>>()
    };
    let bound = |input: &str| {
        Err((
            Kind::Fault,
            format!("sizing input '{input}': the call follows more at inputs than 64"),
        ))
    };
    let value = Some(Value::Float(4194304.0));
    let admitted = |level, levels, branches| Ok((value.clone(), tree(level, levels, branches)));
    let mut reversed = tree(0, 1, 1);
    let own = reversed.len() / 2;
    reversed[own..].reverse();
    let one = admitted_all(&chained(1, 1), &["m0"]);
    assert_eq!(one, vec![admitted(0, 1, 1)]);
    assert_ne!(one, vec![Ok((value.clone(), reversed))]);
    let deepest = chained(64, 1);
    assert_eq!(
        admitted_all(&deepest, &["m0", "m0"]),
        vec![admitted(0, 64, 1), admitted(0, 64, 1)]
    );
    let past = chained(65, 1);
    assert_eq!(
        admitted_all(&past, &["m0", "m1", "m0"]),
        vec![bound("m64"), admitted(1, 65, 1), bound("m64")]
    );
    assert_eq!(
        admitted_all(&chained(5, 2), &["m0"]),
        vec![admitted(0, 5, 2)]
    );
    assert_eq!(
        admitted_all(&chained(6, 2), &["m0", "m1"]),
        vec![bound("m1"), admitted(1, 6, 2)]
    );
}

/// A fault of an input's evidence or of its exceedance count names the input. Where the allocator
/// refuses the room for that sentence, the refusal returns as it came, behind one request, which
/// the limit refuses. The marked fault returns as the marked fault with no request, under the
/// limit and with room: an input's name ahead of a sentence that found no room would read as half
/// a sentence where the handler writes the mark's fixed line.
#[test]
fn a_fault_of_an_input_stands_as_it_came_where_its_name_finds_no_room() {
    let name = Text::from("fill_rate");
    let worded = || Refusal::fault(Text::from("the integer's quotient is by zero"));
    assert_eq!(
        super::of_input(&name, worded()),
        Refusal::fault(Text::from(
            "sizing input 'fill_rate': the integer's quotient is by zero"
        ))
    );
    let fault = worded();
    let (kept, asks) = limited(0, || {
        crate::heap::refusals(|| super::of_input(&name, fault))
    });
    assert_eq!((kept, asks), (worded(), 1), "requests the limit refused");
    for limit in [0, usize::MAX] {
        let mark = Refusal::unfit();
        let (kept, bytes) = limited(limit, || {
            crate::heap::asked(|| super::of_input(&name, mark))
        });
        assert_eq!(
            (kept, bytes),
            (Refusal::unfit(), 0),
            "bytes asked for the mark"
        );
    }
}
