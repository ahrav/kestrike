//! A crash has an empty refusal list and code 2. Only code 0 earns credit.

use std::fmt::Write as _;

use crate::json::{self, Object, Text, Value};

pub(super) struct Output {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

pub(super) struct Refusal {
    pub code: &'static str,
    pub record: Value,
    pub reason: Text,
}

pub(super) fn string(text: &str) -> Value {
    Value::String(text.into())
}

fn header(code: u8, refusals: Vec<Value>) -> Object {
    let mut doc = Object::new();
    doc.insert("command", string("gate"));
    doc.insert("code", Value::Integer(u64::from(code).into()));
    doc.insert("credited", Value::Bool(code == 0));
    doc.insert("refusals", Value::Array(refusals));
    doc
}

impl Output {
    pub fn diagnostic(code: u8, stderr: String) -> Self {
        Self {
            code,
            stdout: String::new(),
            stderr,
        }
    }

    pub fn crash(reason: String) -> Self {
        let mut doc = header(2, vec![]);
        doc.insert("crash", Value::String(reason.into()));
        Self {
            code: 2,
            stdout: json::line(&Value::Object(doc)) + "\n",
            stderr: String::new(),
        }
    }

    pub fn report(refusals: Vec<Refusal>, extra: Object) -> Self {
        let code = u8::from(!refusals.is_empty());
        let mut stderr = String::new();
        let rows = refusals
            .into_iter()
            .map(|r| {
                writeln!(stderr, "verify-receipts: {}: {}", r.code, r.reason)
                    .expect("a String takes formatted text");
                let mut row = Object::new();
                row.insert("code", string(r.code));
                row.insert("record", r.record);
                row.insert("reason", Value::String(r.reason));
                Value::Object(row)
            })
            .collect();
        let mut doc = header(code, rows);
        for (key, value) in extra.into_members() {
            doc.insert(key, value);
        }
        Self {
            code,
            stdout: json::line_sorted(&Value::Object(doc)) + "\n",
            stderr,
        }
    }
}
