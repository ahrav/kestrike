//! Each fixture row pairs the input bytes with one complete verdict line before its terminating newline.

use crate_json::{Integer, Value};

pub(super) struct Row {
    pub group: String,
    pub data: Vec<u8>,
    pub record: String,
    pub pattern: String,
    pub bound: Integer,
    pub what: Option<String>,
    pub code: u8,
    pub line: String,
}

pub(super) const DOCUMENT: &str = include_str!("../../src/peak_rss/verdict_recorded.json");
use super::crate_json;

pub(super) fn identified(doc: &crate_json::Object) -> bool {
    let Some((first, Value::Object(meta))) = doc.iter().next() else {
        return false;
    };
    let facts = [
        ("blob", "2996a86f52d5a633f18d922d0fe9296f51184f4c"),
        ("commit", "ce1525816b1444e46e8c76aa7956bfd395aad89d"),
        ("python", "3.9.25"),
        ("start", "python3 -I -B"),
        (
            "sha256",
            "e2a545ea558bccf91704c266dc7f79eec3992ad069935699e94d0f8fec1a841c",
        ),
    ];
    *first == "recorded"
        && meta.len() == facts.len()
        && facts
            .iter()
            .all(|(k, v)| matches!(meta.get(k), Some(Value::String(s)) if s == v))
}

fn string(v: &Value) -> &str {
    let Value::String(s) = v else {
        panic!("expected text")
    };
    s.to_str().unwrap()
}

pub(super) fn rows() -> Vec<Row> {
    let Value::Object(doc) = crate_json::parse_unique(DOCUMENT).unwrap() else {
        panic!("expected document")
    };
    assert!(identified(&doc), "recorded source identity");
    let Some(Value::Array(rows)) = doc.get("rows") else {
        panic!("expected rows")
    };
    rows.iter()
        .map(|v| {
            let Value::Array(v) = v else {
                panic!("expected row")
            };
            let [
                group,
                data,
                record,
                pattern,
                Value::Integer(bound),
                what,
                Value::Integer(code),
                line,
            ] = v.as_slice()
            else {
                panic!("wrong row shape")
            };
            let data = if let Value::Object(obj) = data {
                let hex = string(obj.get("hex").unwrap());
                assert_eq!(hex.len() % 2, 0);
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect()
            } else {
                string(data).as_bytes().to_vec()
            };
            Row {
                group: string(group).into(),
                data,
                record: string(record).into(),
                pattern: string(pattern).into(),
                bound: bound.clone(),
                what: (what != &Value::Null).then(|| string(what).into()),
                code: code.to_string().parse().unwrap(),
                line: string(line).into(),
            }
        })
        .collect()
}

pub(super) fn assert_line(data: &[u8], actual: &str, expected: &str) {
    if str::from_utf8(data).is_err() {
        let (prefix, _) = expected.split_once(" is not UTF-8 text: ").unwrap();
        let error = actual
            .strip_prefix(&format!("{prefix} is not UTF-8 text: "))
            .unwrap();
        assert!(!error.is_empty() && !error.contains('\n'));
    } else {
        assert_eq!(actual, expected);
    }
}
