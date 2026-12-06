//! `guest.json` stores the run record. [`Record::judge`] classifies the run after its console closes.

use super::console::passing_summary;
use super::inputs::{Accel, Args, BOUNDS, INSTANCE, MODEL, PCI, TEST, VOLUME};
use super::outcome::Outcome;
use super::witnesses::{namespace_gaps, ordered};
use crate::json::{Integer, Object, Value};
use crate::text::Text;

/// QEMU's supervision writes the fields from `reports` to `console_error`; the run's own steps write
/// the rest.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub(super) reports: Vec<String>,
    pub(super) reports_overflow: bool,
    pub(super) ready: Option<String>,
    pub(super) summary: Vec<String>,
    pub(super) guest_exit: Option<i32>,
    pub(super) exit_reports: u64,
    pub(super) qemu_exit: Option<i32>,
    pub(super) qemu_pid: Option<u32>,
    pub(super) qemu_reaped: Option<bool>,
    pub(super) seconds: Option<f64>,
    pub(super) console_truncated: bool,
    pub(super) console_error: Option<String>,
    pub(super) backing_removed: Option<bool>,
    pub(super) bounds: [Integer; 5],
    pub(super) accel: Accel,
    pub(super) inputs: Option<Vec<Input>>,
    pub(super) qemu_version: Option<String>,
    /// The run's id and its attempt.
    pub(super) run: Option<(Text, Text)>,
    /// The backing's path and its size in bytes.
    pub(super) backing: Option<(Text, u64)>,
    pub(super) argv: Option<Vec<Text>>,
    /// The outcome `finish` records and its reason.
    pub(super) ending: Option<(Outcome, Option<Text>)>,
}

/// One of the three inputs whose bytes the run hashed: its flag's name, its absolute path and the
/// digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub(super) name: &'static str,
    pub(super) path: Text,
    pub(super) sha256: String,
}

impl Record {
    pub fn new(args: &Args) -> Self {
        Self {
            reports: Vec::new(),
            reports_overflow: false,
            ready: None,
            summary: Vec::new(),
            guest_exit: None,
            exit_reports: 0,
            qemu_exit: None,
            qemu_pid: None,
            qemu_reaped: None,
            seconds: None,
            console_truncated: false,
            console_error: None,
            backing_removed: None,
            bounds: args.bounded().map(Clone::clone),
            accel: args.accel,
            inputs: None,
            qemu_version: None,
            run: None,
            backing: None,
            argv: None,
            ending: None,
        }
    }

    /// `ids` are the inventory's namespace ids, as [`super::namespace_ids`] returns them.
    pub fn judge(&self, ids: &[Text]) -> Outcome {
        if self.ready.is_none() {
            return Outcome::Handshake;
        }
        let Some(guest_exit) = self.guest_exit else {
            return Outcome::Crashed;
        };
        let passed = passing_summary(&self.summary)
            && ordered(&self.reports)
            && namespace_gaps(&self.reports, ids).is_empty()
            && !self.reports_overflow
            && !self.console_truncated
            && guest_exit == 0
            && self.qemu_exit == Some(0);
        if passed {
            Outcome::Passed
        } else {
            Outcome::Failed
        }
    }

    pub fn value(&self) -> Value {
        let mut record = Object::new();
        record.insert("test_id", text(TEST));
        let mut identity = Object::new();
        for (key, value) in [
            ("volume", VOLUME),
            ("instance", INSTANCE),
            ("model", MODEL),
            ("pci", PCI),
        ] {
            identity.insert(key, text(value));
        }
        record.insert("identity", Value::Object(identity));
        let mut bounds = Object::new();
        for ((name, _, _), value) in BOUNDS.iter().zip(&self.bounds) {
            bounds.insert(*name, Value::Integer(value.clone()));
        }
        bounds.insert("accel", text(self.accel.as_str()));
        record.insert("bounds", Value::Object(bounds));
        record.insert("reports", texts(&self.reports));
        record.insert("reports_overflow", Value::Bool(self.reports_overflow));
        record.insert("ready", self.ready.as_deref().map_or(Value::Null, text));
        record.insert("summary", texts(&self.summary));
        record.insert("guest_exit", self.guest_exit.map_or(Value::Null, number));
        record.insert("exit_reports", whole(self.exit_reports));
        record.insert("qemu_exit", self.qemu_exit.map_or(Value::Null, number));
        let pid = self.qemu_pid.map_or(Value::Null, |pid| whole(pid.into()));
        record.insert("qemu_pid", pid);
        let mut cleanup = Object::new();
        for (key, flag) in [
            ("qemu_reaped", self.qemu_reaped),
            ("backing_removed", self.backing_removed),
        ] {
            if let Some(flag) = flag {
                cleanup.insert(key, Value::Bool(flag));
            }
        }
        record.insert("cleanup", Value::Object(cleanup));
        self.step_members(&mut record);
        Value::Object(record)
    }

    fn step_members(&self, record: &mut Object) {
        if let Some(inputs) = &self.inputs {
            let mut members = Object::new();
            for input in inputs {
                let mut member = Object::new();
                member.insert("path", Value::String(input.path.clone()));
                member.insert("sha256", text(&input.sha256));
                members.insert(input.name, Value::Object(member));
            }
            record.insert("inputs", Value::Object(members));
        }
        if let Some(version) = &self.qemu_version {
            record.insert("qemu_version", text(version));
        }
        if let Some((id, attempt)) = &self.run {
            record.insert("run_id", Value::String(id.clone()));
            record.insert("run_attempt", Value::String(attempt.clone()));
        }
        if let Some((path, bytes)) = &self.backing {
            let mut backing = Object::new();
            backing.insert("path", Value::String(path.clone()));
            backing.insert("bytes", whole(*bytes));
            record.insert("backing", Value::Object(backing));
        }
        if let Some(argv) = &self.argv {
            record.insert(
                "argv",
                Value::Array(argv.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(seconds) = self.seconds {
            record.insert("seconds", Value::Float(seconds));
        }
        if self.console_truncated {
            record.insert("console_truncated", Value::Bool(true));
        }
        if let Some(error) = &self.console_error {
            record.insert("console_error", text(error));
        }
        if let Some((outcome, reason)) = &self.ending {
            record.insert("outcome", text(outcome.words()));
            record.insert("exit", whole(outcome.exit().into()));
            let reason = reason.clone().map_or(Value::Null, Value::String);
            record.insert("reason", reason);
        }
    }
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn texts(values: &[String]) -> Value {
    Value::Array(values.iter().map(|value| text(value)).collect())
}

fn whole(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn number(value: i32) -> Value {
    let digits = value.unsigned_abs().to_string();
    Value::Integer(
        Integer::from_digits(value < 0, &digits).expect("an i32's digits are an integer"),
    )
}
