//! The writer of the samples form: one header line, then each phase's opening line, rows and closing line.

use std::fmt::Write as _;

use serde_json::Value;

use super::ops::{Op, Outcome};
use super::tape::Header;
use super::timed::Sample;

const SAMPLES_FORM: u64 = 1;

pub(crate) const PHASES: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

pub(crate) struct Samples {
    text: String,
    open: Option<&'static str>,
}

impl Samples {
    pub(crate) fn new(header: &Header, run: &str) -> Self {
        let text = format!(
            "{{\"form\":{SAMPLES_FORM},\"kind\":{},\"seed\":{},\"workload_sha256\":{},\"run\":{}}}\n",
            Value::from(header.kind.as_str()),
            header.seed,
            Value::from(header.workload_sha256.as_str()),
            Value::from(run)
        );
        Self { text, open: None }
    }

    pub(crate) fn begin(&mut self, phase: &'static str, begin_us: u64, command_us: Option<u64>) {
        debug_assert!(self.open.is_none());
        self.open = Some(phase);
        let _ = write!(self.text, "{{\"phase\":\"{phase}\",\"begin_us\":{begin_us}");
        if let Some(command_us) = command_us {
            let _ = write!(self.text, ",\"command_us\":{command_us}");
        }
        self.text.push_str("}\n");
    }

    pub(crate) fn rows(&mut self, samples: &[Sample]) {
        for sample in samples {
            let _ = writeln!(
                self.text,
                "[{},{},{},\"{}\",{},{},\"{}\"]",
                sample.intended_us,
                sample.start_us,
                sample.end_us,
                sample.op.word(),
                sample.key,
                sample.bytes,
                sample.outcome.word()
            );
        }
    }

    pub(crate) fn end(&mut self, end_us: u64) {
        if let Some(phase) = self.open.take() {
            let _ = writeln!(self.text, "{{\"phase\":\"{phase}\",\"end_us\":{end_us}}}");
        }
    }

    pub(crate) fn whole(&self) -> bool {
        self.open.is_none()
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }
}

impl Op {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Fill => "fill",
            Self::Invalidate => "invalidate",
        }
    }
}

impl Outcome {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Acked => "acked",
            Self::Refused => "refused",
            Self::Error => "error",
        }
    }
}
