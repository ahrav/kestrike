//! Both JSON documents carry the judgment code before delivery. A crash has an empty refusal list,
//! while a refused report also names each reason on stderr.

use std::fmt::{Display, Write as _};

use crate::json::{self, Object, Text, Value};

pub(super) const TOOL: &str = "verify-receipts";
const CRASH: u8 = 2;

pub(super) struct Output {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

pub struct Refusal {
    pub code: &'static str,
    pub record: Value,
    pub reason: Text,
}

pub(super) fn string(text: &str) -> Value {
    Value::String(text.into())
}

fn header(command: &str, code: u8, refusals: Vec<Value>) -> Object {
    let mut doc = Object::new();
    doc.insert("command", string(command));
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

    pub fn ended(reason: impl Display) -> Self {
        Self::diagnostic(1, format!("{TOOL}: {reason}\n"))
    }

    pub fn crash(reason: String) -> Self {
        Self::crashed("gate", reason)
    }

    pub fn crashed(command: &str, reason: String) -> Self {
        let mut doc = header(command, CRASH, vec![]);
        doc.insert("crash", Value::String(reason.into()));
        Self {
            code: CRASH,
            stdout: json::line(&Value::Object(doc)) + "\n",
            stderr: String::new(),
        }
    }

    pub fn report(refusals: Vec<Refusal>, extra: Object) -> Self {
        Self::emit("gate", refusals, extra)
    }

    pub fn emit(command: &str, refusals: Vec<Refusal>, extra: Object) -> Self {
        let code = u8::from(!refusals.is_empty());
        let mut stderr = String::new();
        let rows = refusals
            .into_iter()
            .map(|r| {
                writeln!(stderr, "{TOOL}: {}: {}", r.code, r.reason)
                    .expect("a String takes formatted text");
                let mut row = Object::new();
                row.insert("code", string(r.code));
                row.insert("record", r.record);
                row.insert("reason", Value::String(r.reason));
                Value::Object(row)
            })
            .collect();
        let mut doc = header(command, code, rows);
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
