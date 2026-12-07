//! Each case writes a scratch tree of copies of the committed documents, with the edits it names,
//! and calls [`context`] over the tree's copies with the tree's stand-in sources.

use std::path::PathBuf;

use super::{RECORD, context};
use crate::acceptance::{Context, ROWS};
use crate::hit_gate::run_support::client_named;
use crate::hit_gate::test_support::top;
use crate::hit_gate::{
    self, Form, Kind, MANIFEST, OBLIGATIONS, ObligationIds, Refusal, parse, read_document,
    read_file,
};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::frame_support::Tree;
use crate::measurement_frame::records_support::{committed, object};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::{self as mf, CLASSES, RECORDS_PATH, Sources};
use crate::python::hexdigest;
use crate::recovery_packages::{self as rp, KINDS};
use crate::text::{Text, text};

const QUINT: &str = "verification/quint/expected.json";
const SIZING: &str = "verification/measurement/sizing.json";
const FRAME: &str = "verification/measurement/frame.json";
const REVISIONS: &str = "verification/measurement/revisions.json";
const DOCUMENTS: [&str; 8] = [
    MANIFEST,
    OBLIGATIONS,
    QUINT,
    SIZING,
    FRAME,
    "verification/measurement/statistics.json",
    "verification/measurement/policy.json",
    REVISIONS,
];

/// A change a case makes to one committed document before the tree holds it.
#[derive(Clone, Copy)]
enum Edit {
    Removed,
    Bytes(&'static [u8]),
    Json(fn(&mut Value)),
}

fn decoded(bytes: &[u8]) -> Value {
    json::parse(std::str::from_utf8(bytes).expect("the document is UTF-8"))
        .expect("a JSON document")
}

fn applied(bytes: Option<Vec<u8>>, edit: Edit) -> Option<Vec<u8>> {
    match edit {
        Edit::Removed => None,
        Edit::Bytes(bytes) => Some(bytes.to_vec()),
        Edit::Json(change) => {
            let mut value = decoded(&bytes.expect("a JSON edit changes a document the tree holds"));
            change(&mut value);
            Some(json::dump(&value).into_bytes())
        }
    }
}

/// `written` holds `None` for each document the case removed and `Some` of the bytes of each file
/// it writes. Every call of a case takes its one `sources`.
struct Case {
    tree: Tree,
    sources: Sources,
    written: Vec<(&'static str, Option<Vec<u8>>)>,
}

impl Case {
    fn new(edits: &[(&'static str, Edit)]) -> Self {
        for (path, _) in edits {
            assert!(DOCUMENTS.contains(path), "{path} is a document of the case");
        }
        let written: Vec<_> = DOCUMENTS
            .iter()
            .map(|path| {
                let committed = std::fs::read(top().join(path))
                    .unwrap_or_else(|error| panic!("{path}: {error}"));
                let mut bytes = Some(committed);
                for (_, edit) in edits.iter().filter(|(at, _)| at == path) {
                    bytes = applied(bytes, *edit);
                }
                (*path, bytes)
            })
            .collect();
        let files: Vec<(&str, &[u8])> = written
            .iter()
            .filter_map(|(path, bytes)| Some((*path, bytes.as_deref()?)))
            .collect();
        let tree = Tree::committed(&[], &files);
        let sources = tree.sources();
        Self {
            tree,
            sources,
            written,
        }
    }

    fn path(&self, document: &str) -> PathBuf {
        self.tree.root().join(document)
    }

    fn bytes(&self, document: &str) -> &[u8] {
        self.written
            .iter()
            .find(|(path, _)| *path == document)
            .and_then(|(_, bytes)| bytes.as_deref())
            .unwrap_or_else(|| panic!("the case wrote {document}"))
    }

    fn value(&self, document: &str) -> Value {
        decoded(self.bytes(document))
    }

    fn context(&mut self) -> Result<(Context, Value), Refusal> {
        let root = self.tree.root().to_path_buf();
        context(
            &mut self.sources,
            &root.join(MANIFEST),
            &root.join(OBLIGATIONS),
            &root.join(RECORDS_PATH),
            &root.join(QUINT),
            &root.join(SIZING),
        )
    }

    fn passes(&mut self) -> (Context, Value) {
        self.context()
            .unwrap_or_else(|refusal| panic!("the documents give a context: {refusal}"))
    }

    fn refusal(&mut self) -> Refusal {
        match self.context() {
            Ok(_) => panic!("the edited documents give a context"),
            Err(refusal) => refusal,
        }
    }
}

fn at<'a>(value: &'a mut Value, keys: &[&str]) -> &'a mut Value {
    keys.iter().fold(value, |value, key| {
        object(value)
            .get_mut(key)
            .unwrap_or_else(|| panic!("the document holds {key}"))
    })
}

fn qualification(manifest: &Value) -> &Value {
    match manifest {
        Value::Object(top) => top.get("qualification").expect("a qualification"),
        other => panic!("a manifest is an object, not {other:?}"),
    }
}

fn listed(catalog: &mut Value) -> &mut Vec<Value> {
    match at(catalog, &["records"]) {
        Value::Array(records) => records,
        other => panic!("the records are a list, not {other:?}"),
    }
}

fn ids(catalog: &Value) -> Vec<Value> {
    items(members(catalog).get("records").expect("records"))
        .iter()
        .map(|record| members(record).get("id").expect("an id").clone())
        .collect()
}

fn record(id: Value) -> Value {
    let mut record = Object::new();
    record.insert("id", id);
    Value::Object(record)
}

fn whole(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn versioned(manifest: &mut Value) {
    *at(manifest, &["version"]) = whole(99);
}

fn unrated(manifest: &mut Value) {
    *at(manifest, &["qualification", "offered_rate"]) = whole(0);
}

fn toolchain_client(manifest: &mut Value) {
    client_named(manifest, "toolchain");
}

fn dependencies_client(manifest: &mut Value) {
    client_named(manifest, "dependencies");
}

fn driver_client(manifest: &mut Value) {
    client_named(manifest, "driver");
}

fn qualified(manifest: &mut Value) {
    *at(manifest, &["qualification", "preservation", "qualified"]) = Value::Bool(true);
}

fn unqualified(manifest: &mut Value) {
    object(manifest).remove("qualification");
}

fn uncredited(manifest: &mut Value) {
    *at(manifest, &["packages", "credit"]) = Value::Object(Object::new());
}

fn first_twice(catalog: &mut Value) {
    let records = listed(catalog);
    let first = records[0].clone();
    records.push(first);
}

fn one_and_one_point_zero(catalog: &mut Value) {
    listed(catalog).extend([record(whole(1)), record(Value::Float(1.0))]);
}

fn one_and_two(catalog: &mut Value) {
    listed(catalog).extend([record(whole(1)), record(whole(2))]);
}

fn numbered(catalog: &mut Value) {
    listed(catalog).push(record(whole(1)));
}

fn manifest_read(case: &mut Case) -> Refusal {
    read_document(&case.path(MANIFEST), Form::Text).expect_err("the manifest is refused")
}

fn catalog_read(case: &mut Case) -> Refusal {
    read_file(
        &case.path(OBLIGATIONS),
        Form::Text,
        &Text::from("catalog"),
        None,
    )
    .expect_err("the catalog is unreadable")
}

fn quint_read(case: &mut Case) -> Refusal {
    read_file(
        &case.path(QUINT),
        Form::Path,
        &Text::from("Quint manifest"),
        None,
    )
    .expect_err("the Quint manifest is unreadable")
}

fn catalog_parse(case: &mut Case) -> Refusal {
    parse(case.bytes(OBLIGATIONS), &Text::from("catalog")).expect_err("the catalog is no JSON")
}

fn gate_check(case: &mut Case) -> Refusal {
    let ids = ObligationIds::of(&ids(&case.value(OBLIGATIONS))).expect("the ids form a set");
    hit_gate::check(&case.value(MANIFEST), &ids).expect_err("the hit gate refuses")
}

fn records_load(case: &mut Case) -> Refusal {
    mf::load(&case.path(RECORDS_PATH)).expect_err("the records are refused")
}

fn sizing_read(case: &mut Case) -> Refusal {
    read_file(
        &case.path(SIZING),
        Form::Path,
        &Text::from("sizing worksheet"),
        None,
    )
    .expect_err("the worksheet is unreadable")
}

fn frame_check(case: &mut Case) -> Refusal {
    let (records, log) = committed();
    let manifest = case.value(MANIFEST);
    mf::check(
        &mut case.sources,
        records,
        log,
        qualification(&manifest),
        None,
    )
    .expect_err("the frame's check refuses")
}

fn packages_check(case: &mut Case) -> Refusal {
    rp::check(&case.value(MANIFEST)).expect_err("the packages' check refuses")
}

fn textless(case: &mut Case) -> Refusal {
    let last = ids(&case.value(OBLIGATIONS)).len() - 1;
    Refusal::fault(text!(
        "catalog holds record ",
        last,
        " whose id is of type int, where a text names the record"
    ))
}

fn quint_parse(case: &mut Case) -> Refusal {
    parse(case.bytes(QUINT), &Text::from("Quint manifest"))
        .expect_err("the Quint manifest is no JSON")
}

/// The refusal a defect gives: a sentence of `context` itself, or the refusal that the function
/// computes from the case's edited documents, whose sentence holds the named part.
#[derive(Clone, Copy)]
enum Expected {
    Sentence(Kind, &'static str),
    Owner(&'static str, fn(&mut Case) -> Refusal),
}

struct Defect {
    name: &'static str,
    edits: Vec<(&'static str, Edit)>,
    expected: Expected,
}

fn defect(name: &'static str, edits: &[(&'static str, Edit)], expected: Expected) -> Defect {
    Defect {
        name,
        edits: edits.to_vec(),
        expected,
    }
}

fn judged(name: &str, expected: Expected, case: &mut Case, found: &Refusal) {
    match expected {
        Expected::Sentence(kind, sentence) => {
            assert_eq!(
                (found.kind(), found.to_string().as_str()),
                (kind, sentence),
                "{name}"
            );
        }
        Expected::Owner(part, owner) => {
            let root = Text::from_os(case.tree.root().as_os_str()).repr();
            assert!(
                !part.ends_with('\'') || root.starts_with('\''),
                "{name}: the library writes the scratch path as {root}, so the runner's \
                 temporary directory holds a single quote and no double quote"
            );
            assert!(found.to_string().contains(part), "{name}: {found}");
            assert_eq!(*found, owner(case), "{name}");
        }
    }
}

/// Each defect of one document, in the order of the steps that refuse it.
fn defects() -> Vec<Defect> {
    use Edit::{Bytes, Json, Removed};
    use Expected::{Owner, Sentence};
    let fault = |sentence| Sentence(Kind::Fault, sentence);
    vec![
        defect(
            "an unreadable manifest",
            &[(MANIFEST, Removed)],
            Owner("manifest '", manifest_read),
        ),
        defect(
            "a manifest that is no JSON",
            &[(MANIFEST, Bytes(b"{"))],
            Owner(" is not JSON: ", manifest_read),
        ),
        defect(
            "a manifest its check refuses",
            &[(MANIFEST, Json(versioned))],
            Sentence(Kind::Refused, "malformed hardware manifest: version 99"),
        ),
        defect(
            "an unreadable catalog",
            &[(OBLIGATIONS, Removed)],
            Owner("catalog '", catalog_read),
        ),
        defect(
            "an unreadable Quint manifest",
            &[(QUINT, Removed)],
            Owner("Quint manifest PosixPath('", quint_read),
        ),
        defect(
            "a catalog that is no JSON",
            &[(OBLIGATIONS, Bytes(b"["))],
            Owner("catalog is not JSON: ", catalog_parse),
        ),
        defect(
            "a catalog that is a list",
            &[(OBLIGATIONS, Bytes(b"[]"))],
            fault("catalog is of type list, where an object with records is read"),
        ),
        defect(
            "a catalog without records",
            &[(OBLIGATIONS, Bytes(b"{}"))],
            fault("catalog holds no records"),
        ),
        defect(
            "records that hold no items",
            &[(OBLIGATIONS, Bytes(b"{\"records\": 5}"))],
            fault("catalog holds records of type int, which holds no items"),
        ),
        defect(
            "a record that is no object",
            &[(OBLIGATIONS, Bytes(b"{\"records\": [{\"id\": \"a\"}, 5]}"))],
            fault("catalog holds record 1 of type int, where an object with an id is read"),
        ),
        defect(
            "records that are an object",
            &[(OBLIGATIONS, Bytes(b"{\"records\": {\"a\": 1}}"))],
            fault("catalog holds record 0 of type str, where an object with an id is read"),
        ),
        defect(
            "records that are a text",
            &[(OBLIGATIONS, Bytes(b"{\"records\": \"ab\"}"))],
            fault("catalog holds record 0 of type str, where an object with an id is read"),
        ),
        defect(
            "a record without an id",
            &[(OBLIGATIONS, Bytes(b"{\"records\": [{\"id\": \"a\"}, {}]}"))],
            fault("catalog holds record 1 without an id"),
        ),
        defect(
            "an id that is an array",
            &[(
                OBLIGATIONS,
                Bytes(b"{\"records\": [{\"id\": \"a\"}, {\"id\": []}]}"),
            )],
            fault("obligation id 1 is of type list, which is no set member"),
        ),
        defect(
            "an id that is an object",
            &[(
                OBLIGATIONS,
                Bytes(b"{\"records\": [{\"id\": \"a\"}, {\"id\": {}}]}"),
            )],
            fault("obligation id 1 is of type dict, which is no set member"),
        ),
        defect(
            "an array id behind a repeated id",
            &[(
                OBLIGATIONS,
                Bytes(b"{\"records\": [{\"id\": \"a\"}, {\"id\": \"a\"}, {\"id\": []}]}"),
            )],
            fault("obligation id 2 is of type list, which is no set member"),
        ),
        defect(
            "a record that is no object behind an array id",
            &[(OBLIGATIONS, Bytes(b"{\"records\": [{\"id\": []}, 5]}"))],
            fault("catalog holds record 1 of type int, where an object with an id is read"),
        ),
        defect(
            "a repeated record",
            &[(OBLIGATIONS, Json(first_twice))],
            Sentence(Kind::Refused, "malformed catalog: a record id repeats"),
        ),
        defect(
            "ids 1 and 1.0",
            &[(OBLIGATIONS, Json(one_and_one_point_zero))],
            Sentence(Kind::Refused, "malformed catalog: a record id repeats"),
        ),
        defect(
            "a qualification the hit gate refuses",
            &[(MANIFEST, Json(unrated))],
            Owner("malformed qualification: offered_rate", gate_check),
        ),
        defect(
            "a client role named toolchain",
            &[(MANIFEST, Json(toolchain_client))],
            Owner(
                "malformed qualification: role toolchain has the name",
                gate_check,
            ),
        ),
        defect(
            "a client role named dependencies",
            &[(MANIFEST, Json(dependencies_client))],
            Owner(
                "malformed qualification: role dependencies has the name",
                gate_check,
            ),
        ),
        defect(
            "a manifest without a qualification",
            &[(MANIFEST, Json(unqualified))],
            Owner("malformed qualification: keys", gate_check),
        ),
        defect(
            "an unreadable frame record",
            &[(FRAME, Removed)],
            Owner("frame PosixPath('", records_load),
        ),
        defect(
            "a revision log that is no JSON",
            &[(REVISIONS, Bytes(b"["))],
            Owner("revision log is not JSON: ", records_load),
        ),
        defect(
            "an unreadable sizing worksheet",
            &[(SIZING, Removed)],
            Owner("sizing worksheet PosixPath('", sizing_read),
        ),
        defect(
            "a preservation marked qualified",
            &[(MANIFEST, Json(qualified))],
            Owner(
                "malformed measurement records: the frame pins another hit gate than ",
                frame_check,
            ),
        ),
        defect(
            "an empty credit interface",
            &[(MANIFEST, Json(uncredited))],
            Owner("credit interface", packages_check),
        ),
        defect(
            "an id that is no text",
            &[(OBLIGATIONS, Json(numbered))],
            Owner("whose id is of type int", textless),
        ),
        defect(
            "a Quint manifest that is no JSON",
            &[(QUINT, Bytes(b"["))],
            Owner("Quint manifest is not JSON: ", quint_parse),
        ),
    ]
}

fn named(name: &str) -> Defect {
    defects()
        .into_iter()
        .find(|defect| defect.name == name)
        .unwrap_or_else(|| panic!("a defect is named {name}"))
}

#[test]
fn each_refusal_and_fault_fires_alone_beside_the_unedited_documents() {
    Case::new(&[]).passes();
    for defect in defects() {
        let mut case = Case::new(&defect.edits);
        let found = case.refusal();
        judged(defect.name, defect.expected, &mut case, &found);
    }
}

#[test]
fn a_client_role_of_another_name_passes_the_hit_gates_check_and_meets_the_frames() {
    let found = Case::new(&[(MANIFEST, Edit::Json(driver_client))]).refusal();
    assert!(
        found
            .to_string()
            .contains("the frame pins another hit gate"),
        "{found}"
    );
}

#[test]
fn an_empty_object_or_text_of_records_reads_as_an_empty_list() {
    let refusal =
        |records: &'static [u8]| Case::new(&[(OBLIGATIONS, Edit::Bytes(records))]).refusal();
    let listed = refusal(b"{\"records\": []}");
    assert!(!listed.to_string().starts_with("catalog holds"), "{listed}");
    for empty in [&b"{\"records\": {}}"[..], b"{\"records\": \"\"}"] {
        assert_eq!(refusal(empty), listed);
    }
}

#[test]
fn the_earlier_of_two_steps_refuses() {
    let pairs = [
        ("an unreadable manifest", "an unreadable catalog"),
        ("a manifest its check refuses", "an unreadable catalog"),
        ("an unreadable catalog", "an unreadable Quint manifest"),
        ("an unreadable Quint manifest", "a catalog that is no JSON"),
        ("a repeated record", "a qualification the hit gate refuses"),
        (
            "a qualification the hit gate refuses",
            "an unreadable frame record",
        ),
        (
            "an unreadable frame record",
            "an unreadable sizing worksheet",
        ),
        (
            "an unreadable sizing worksheet",
            "a preservation marked qualified",
        ),
        (
            "a preservation marked qualified",
            "an empty credit interface",
        ),
        ("an empty credit interface", "an id that is no text"),
        ("an id that is no text", "a Quint manifest that is no JSON"),
    ];
    for (first, second) in pairs {
        let (first, second) = (named(first), named(second));
        let mut edits = first.edits.clone();
        edits.extend(second.edits.iter().copied());
        let mut case = Case::new(&edits);
        let found = case.refusal();
        judged(
            &format!("{} ahead of {}", first.name, second.name),
            first.expected,
            &mut case,
            &found,
        );
    }
}

#[test]
fn the_owning_judges_validate_the_records_and_manifest() {
    let mut early = Case::new(&[(SIZING, Edit::Removed)]);
    early.refusal();
    assert!(!early.tree.unread().is_empty());
    let mut control = Case::new(&[]);
    control.passes();
    assert!(
        control.tree.unread().is_empty(),
        "{:?}",
        control.tree.unread()
    );
    let mut case = Case::new(&[(MANIFEST, Edit::Json(qualified))]);
    let found = case.refusal();
    assert!(
        found
            .to_string()
            .contains("the frame pins another hit gate"),
        "{found}"
    );
    assert!(case.tree.unread().is_empty(), "{:?}", case.tree.unread());
    let found = Case::new(&[(MANIFEST, Edit::Json(uncredited))]).refusal();
    assert!(found.to_string().contains("credit interface"), "{found}");
    let found = Case::new(&[(OBLIGATIONS, Edit::Json(first_twice))]).refusal();
    assert!(
        found
            .to_string()
            .contains("malformed catalog: a record id repeats"),
        "{found}"
    );
}

#[test]
fn the_unedited_documents_give_their_digests_items_catalog_and_log() {
    let mut case = Case::new(&[]);
    let (context, log) = case.passes();
    let manifest = case.value(MANIFEST);
    assert_eq!(context.document, manifest);
    for (digest, document) in [
        (&context.manifest_sha256, MANIFEST),
        (&context.catalog_sha256, OBLIGATIONS),
        (&context.quint_sha256, QUINT),
        (&context.sizing_sha256, SIZING),
    ] {
        assert_eq!(*digest, hexdigest(case.bytes(document)), "{document}");
    }
    assert_eq!(context.sizing, case.bytes(SIZING));
    assert_eq!(context.quint, case.value(QUINT));
    let (records, committed_log) = committed();
    assert_eq!(&context.records, records);
    assert_eq!(&log, committed_log);
    let mut catalog = case.value(OBLIGATIONS);
    let ids = ids(&catalog);
    let entries = listed(&mut catalog).clone();
    assert_eq!(context.catalog.len(), entries.len());
    for (((key, value), entry), id) in context.catalog.iter().zip(&entries).zip(&ids) {
        assert_eq!((&Value::String(key.clone()), value), (id, entry));
    }
    let set = ObligationIds::of(&ids).expect("the committed ids form a set");
    let gate = hit_gate::check(&manifest, &set).expect("the hit gate passes");
    let frame = mf::check(
        &mut case.sources,
        records,
        &log,
        qualification(&manifest),
        None,
    )
    .expect("the frame passes");
    let packages = rp::check(&manifest).expect("the packages pass");
    assert!(!gate.is_empty() && !packages.is_empty());
    assert!(frame.iter().any(|item| !gate.contains(item)));
    let named = [gate, frame, packages].concat();
    let mut expected: Vec<Text> = Vec::new();
    for item in named {
        if !expected.contains(&item) {
            expected.push(item);
        }
    }
    assert_eq!(context.open, expected);
    assert_eq!(context.classes, CLASSES.map(|(name, _)| name));
    assert_eq!(context.rows, ROWS);
    assert_eq!(context.kinds, KINDS);
}

fn running_row(manifest: &Value) -> Text {
    let mut manifest = manifest.clone();
    let profile = match qualification(&manifest) {
        Value::Object(q) => match q.get("profile") {
            Some(Value::String(profile)) => profile.to_string(),
            other => panic!("the qualification names its profile, not {other:?}"),
        },
        other => panic!("the qualification is an object, not {other:?}"),
    };
    let rows = object(at(&mut manifest, &["profiles", &profile, "platforms"]));
    rows.iter()
        .find(|(_, disposition)| *disposition == Value::String(Text::from("runs")))
        .map(|(row, _)| row.clone())
        .expect("the profile runs on a platform row")
}

fn unsupported(manifest: &mut Value) {
    let row = running_row(manifest).to_string();
    *at(manifest, &["platforms", &row, "supported"]) = Value::Bool(false);
}

#[test]
fn an_item_two_owners_name_stands_once_at_its_first_place() {
    let mut case = Case::new(&[(MANIFEST, Edit::Json(unsupported))]);
    let (context, _) = case.passes();
    let manifest = case.value(MANIFEST);
    let item = text!("platform row ", running_row(&manifest), " is unsupported");
    let set = ObligationIds::of(&ids(&case.value(OBLIGATIONS))).expect("the ids form a set");
    let gate = hit_gate::check(&manifest, &set).expect("the hit gate passes");
    let (records, log) = committed();
    let frame = mf::check(
        &mut case.sources,
        records,
        log,
        qualification(&manifest),
        None,
    )
    .expect("the frame passes");
    let packages = rp::check(&manifest).expect("the packages pass");
    assert!(gate.contains(&item) && packages.contains(&item), "{item}");
    let mut first: Vec<Text> = Vec::new();
    for named in [gate, frame, packages].concat() {
        if !first.contains(&named) {
            first.push(named);
        }
    }
    let places: Vec<usize> = (0..context.open.len())
        .filter(|at| context.open[*at] == item)
        .collect();
    assert_eq!(
        places,
        [first
            .iter()
            .position(|named| *named == item)
            .expect("named")]
    );
}

#[test]
fn ids_one_and_one_point_zero_repeat_where_one_and_two_reach_the_catalog() {
    let found = Case::new(&[(OBLIGATIONS, Edit::Json(one_and_one_point_zero))]).refusal();
    assert_eq!(
        found,
        Refusal::refused(Text::from("malformed catalog: a record id repeats"))
    );
    let mut case = Case::new(&[(OBLIGATIONS, Edit::Json(one_and_two))]);
    let found = case.refusal();
    let count = ids(&case.value(OBLIGATIONS)).len();
    assert_eq!(
        found,
        Refusal::fault(text!(
            "catalog holds record ",
            count - 2,
            " whose id is of type int, where a text names the record"
        ))
    );
}

#[test]
fn the_sizing_worksheet_stands_in_the_context_as_the_bytes_read() {
    let bytes: &[u8] = b"no JSON\n";
    let (context, _) = Case::new(&[(SIZING, Edit::Bytes(bytes))]).passes();
    assert_eq!(context.sizing, bytes);
    assert_eq!(context.sizing_sha256, hexdigest(bytes));
    assert_eq!(
        context.sizing_sha256,
        "5374c7a1eb8670d34b4c5d137bb48db8608f049922aefbe7c67d84fd8e75157b"
    );
}

#[test]
fn obligation_ids_keep_the_first_of_equal_ids_and_fault_on_an_array_or_an_object() {
    let named = |name: &str| Value::String(Text::from(name));
    let members = |ids: &[Value]| -> Vec<Value> {
        ObligationIds::of(ids)
            .expect("the ids form a set")
            .iter()
            .cloned()
            .collect()
    };
    let distinct = [named("a"), whole(1), named("b")];
    assert_eq!(members(&distinct), distinct);
    let equal = [
        whole(1),
        Value::Float(1.0),
        Value::Bool(true),
        named("a"),
        named("a"),
    ];
    assert_eq!(members(&equal), [whole(1), named("a")]);
    let nan = ObligationIds::of(&[Value::Float(f64::NAN), Value::Float(f64::NAN)]);
    assert_eq!(nan.map(|set| set.len()), Ok(1));
    for (member, kind) in [
        (Value::Array(Vec::new()), "list"),
        (Value::Object(Object::new()), "dict"),
    ] {
        assert_eq!(
            ObligationIds::of(&[named("a"), member]).map(|set| set.len()),
            Err(Refusal::fault(text!(
                "obligation id 1 is of type ",
                kind,
                ", which is no set member"
            )))
        );
    }
}

#[test]
fn the_record_path_names_the_committed_acceptance_record() {
    let what = Text::from("acceptance record");
    let data = read_file(&top().join(RECORD), Form::Path, &what, None)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    let record = parse(&data, &what).unwrap_or_else(|refusal| panic!("{refusal}"));
    for key in ["sources", "classes", "columns"] {
        assert!(members(&record).get(key).is_some(), "{key}");
    }
}
