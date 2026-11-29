//! The cases share one load of the committed records. For a document that differs from its committed
//! version under [`equal`], [`build`] hashes the bytes of `json::dump(document)` with SHA-256.

use std::sync::LazyLock;

use super::records::{Record, RecordKind, Records, load, pin};
use super::test_support::members;
use super::vocabulary::RECORDS_PATH;
use crate::hit_gate::test_support::top;
use crate::json::{self, Object, Value};
use crate::python::{equal, hexdigest, less};

static COMMITTED: LazyLock<(Records, Value)> = LazyLock::new(|| {
    load(&top().join(RECORDS_PATH))
        .unwrap_or_else(|refusal| panic!("the committed records load: {refusal}"))
});

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_records.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn committed() -> &'static (Records, Value) {
    &COMMITTED
}

pub(crate) fn recorded_result(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

pub(crate) type Edit<'a> = Option<&'a dyn Fn(&mut Value)>;

pub(crate) fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn version(document: &Value) -> &Value {
    members(document)
        .get("version")
        .expect("the record holds a version")
}

/// With `relog`, the policy pins the frame and statistics as built, and each kind's log keeps the
/// committed entries of a lower version and ends at the built record's pin.
pub(crate) fn build(
    frame: Edit<'_>,
    statistics: Edit<'_>,
    policy: Edit<'_>,
    relog: bool,
) -> (Records, Value) {
    let (records, log) = committed();
    let mut documents = RecordKind::ALL.map(|kind| records.get(kind).document().clone());
    for (document, edit) in documents.iter_mut().zip([frame, statistics, policy]) {
        if let Some(edit) = edit {
            edit(document);
        }
    }
    let digest = |documents: &[Value; 3], kind: RecordKind| {
        let record = records.get(kind);
        let document = &documents[kind as usize];
        if equal(document, record.document()) {
            record.sha256().to_owned()
        } else {
            hexdigest(json::dump(document).as_bytes())
        }
    };
    if relog {
        for kind in [RecordKind::Frame, RecordKind::Statistics] {
            let mut pinned = Object::new();
            pinned.insert("version", version(&documents[kind as usize]).clone());
            pinned.insert("sha256", Value::String(digest(&documents, kind).into()));
            object(&mut documents[RecordKind::Policy as usize])
                .insert(kind.name(), Value::Object(pinned));
        }
    }
    let digests = RecordKind::ALL.map(|kind| digest(&documents, kind));
    let mut finished = documents.into_iter().zip(digests);
    let built = Records::of(RecordKind::ALL.map(|_| {
        let (document, sha256) = finished.next().expect("one document of each kind");
        Record::of(document, sha256)
    }));
    if !relog {
        return (built, log.clone());
    }
    let Value::Object(committed_log) = log else {
        panic!("the committed log is an object, not {log:?}");
    };
    let mut relogged = Object::new();
    for kind in RecordKind::ALL {
        let current = version(built.get(kind).document());
        let Some(Value::Array(entries)) = committed_log.get(kind.name()) else {
            panic!("the committed log lists {}", kind.name());
        };
        let mut kept: Vec<Value> = entries
            .iter()
            .filter(|entry| less(version(entry), current).expect("the versions are numbers"))
            .cloned()
            .collect();
        kept.push(pin(&built, kind).expect("a built record holds its version"));
        relogged.insert(kind.name(), Value::Array(kept));
    }
    (built, Value::Object(relogged))
}
