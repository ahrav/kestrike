//! Each recorded row holds a listing, its architecture and its declared callees with the walk's
//! judgment or refusal sentence. A row can supply the listing as a committed fixture's name.

use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;

use super::End;
use super::walk::judge_extent;
use crate::json::{self, Object, Value};
use crate::text::Text;

const SOURCE: &str = include_str!("walk_recorded.json");
static RECORD: LazyLock<Value> = LazyLock::new(|| json::parse_unique(SOURCE).unwrap());

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("an object: {value:?}")
    };
    object
}

fn text(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text: {value:?}")
    };
    text
}

pub(super) fn fixture(name: &str) -> Text {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/tag-compare/fixtures")
        .join(format!("{name}.txt"));
    Text::from(fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}")))
}

fn callees(value: &Value) -> Rc<[(Text, usize)]> {
    let Value::Array(pairs) = value else {
        panic!("a list of callees: {value:?}")
    };
    pairs
        .iter()
        .map(|pair| {
            let Value::Array(pair) = pair else {
                panic!("a pair: {pair:?}")
            };
            let count = match &pair[1] {
                Value::Bool(flag) => usize::from(*flag),
                Value::Integer(count) => count.to_string().parse().unwrap(),
                other => panic!("a count: {other:?}"),
            };
            (text(&pair[0]).clone(), count)
        })
        .collect()
}

fn reason(end: &End) -> String {
    match end {
        End::Refused(sentence) => sentence.to_string(),
        End::Raised { class, statement } if statement.is_empty() => format!("{class:?}"),
        End::Raised { statement, .. } => statement.clone(),
    }
}

#[test]
fn every_recorded_listing_gets_its_recorded_judgment() {
    let head = object(object(&RECORD).get("recorded").unwrap());
    let Some(Value::Array(rows)) = object(&RECORD).get("rows") else {
        panic!("the record holds rows")
    };
    assert_eq!(head.get("rows"), Some(&Value::Integer(rows.len().into())));
    assert!(rows.len() >= 180, "{} rows", rows.len());
    for (at, row) in rows.iter().enumerate() {
        let row = object(row);
        let arch = match text(row.get("arch").unwrap()).to_str().unwrap() {
            "x86-64" => "x86-64",
            "aarch64" => "aarch64",
            other => panic!("row {at}: architecture {other}"),
        };
        let listing = match (row.get("fixture"), row.get("text")) {
            (Some(name), None) => fixture(text(name).to_str().unwrap()),
            (None, Some(listing)) => text(listing).clone(),
            _ => panic!("row {at} names a fixture or a text"),
        };
        let judged = judge_extent(arch, &listing, &callees(row.get("callees").unwrap()));
        match (row.get("judged"), row.get("refused")) {
            (Some(expected), None) => assert_eq!(
                json::indented_by_nonfinite(&Value::Object(judged.unwrap()), 2),
                json::indented_by_nonfinite(expected, 2),
                "row {at}: {listing}"
            ),
            (None, Some(sentence)) => assert_eq!(
                judged.as_ref().map_err(reason).err().as_deref(),
                text(sentence).to_str(),
                "row {at}: {listing}"
            ),
            _ => panic!("row {at} holds a judgment or a refusal"),
        }
    }
}
