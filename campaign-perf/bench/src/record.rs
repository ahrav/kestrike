//! A run's `cell-record` states what the run took and the SHA-256 of the samples that its judge read.

use crate::inputs::Kind;
use crate::json::{self, Value};

pub(crate) const RECORD: &str = "cell-record";

pub(crate) const CLOCK: &str = "scripted";

const FORM: u64 = 1;

/// What a program launched, which the run's record has to state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launched {
    pub(crate) run: String,
    pub(crate) kind: Kind,
    pub(crate) seed: u64,
    /// The SHA-256 of the workload bytes that the program read for the kind.
    pub(crate) workload_sha256: String,
    pub(crate) shape_sha256: String,
    pub(crate) compare: &'static str,
    /// The SHA-256 of the measure executable that `check build` published.
    pub(crate) executable_sha256: String,
}

pub(crate) struct Record(Value);

impl Record {
    pub(crate) fn of(text: &str, launched: &Launched) -> Result<Self, String> {
        Self::exited(text, launched, 0)
    }

    pub(crate) fn exited(text: &str, launched: &Launched, exit: u64) -> Result<Self, String> {
        let record = json::parse(text)?;
        let word = |name: &str| record.member(name).and_then(Value::text);
        let shape = record
            .member("shape")
            .and_then(|shape| shape.member("sha256"));
        let stated = [
            ("run", word("run"), &*launched.run),
            ("kind", word("kind"), launched.kind.word()),
            (
                "workload",
                word("workload_sha256"),
                &launched.workload_sha256,
            ),
            ("shape", shape.and_then(Value::text), &launched.shape_sha256),
            ("compare", word("compare"), launched.compare),
            ("clock", word("clock"), CLOCK),
            (
                "executable",
                word("executable_sha256"),
                &launched.executable_sha256,
            ),
        ];
        for (name, stated, wanted) in stated {
            if stated != Some(wanted) {
                return Err(format!("the record is of another {name} than {wanted}"));
            }
        }
        for (name, wanted) in [("form", FORM), ("exit", exit), ("seed", launched.seed)] {
            if record.member(name).and_then(Value::whole) != Some(wanted) {
                return Err(format!("the record is of another {name} than {wanted}"));
            }
        }
        Ok(Self(record))
    }

    pub(crate) fn samples_sha256(&self) -> Result<&str, String> {
        let digest = self.0.member("samples_sha256").and_then(Value::text);
        digest.ok_or_else(|| "the record states no digest of the samples file".to_owned())
    }

    pub(crate) fn generator(&self) -> Option<&Value> {
        self.0.member("generator")
    }
}
