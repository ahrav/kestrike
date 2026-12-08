//! Whether a lane's measurement is a basis for a domain's deadlines, and the [`Basis`] that holds one.
//!
//! Each sentence writes a value by `python::repr` or `python::str_of` and compares values by
//! `python::equal`, `same` and `less`. A quoted text, a string inside a list or a record included,
//! escapes the code points Python 3.9 escapes, except that [`Text::repr`] writes a code point Unicode
//! 13.0 leaves unassigned as itself. `str_of` writes a bare text as the text itself.

use crate::json::{Integer, Object, Value};
use crate::python::{equal, less, repr, same, str_of};
use crate::text::{Text, text};

/// An enveloped domain: `asan`, the sanitized lane, or `qemu`, the guest lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    Asan,
    Qemu,
}

/// Each domain's deadlines, in the order its lane applies them and the deadline rule writes their gaps.
pub const DEADLINES: [(Domain, [&str; 2]); 2] = [
    (Domain::Asan, ["build", "run"]),
    (Domain::Qemu, ["handshake", "run"]),
];

/// The QEMU accelerators the guest lane runs under; a measurement holds under the one it was taken with.
pub const ACCELERATORS: [&str; 2] = ["kvm", "tcg"];

pub const GUEST_RESOURCES: [&str; 3] = ["cpus", "memory_mib", "backing_mib"];

/// Every figure of a basis lies below this bound, so a deadline's factor times its seconds is a finite
/// double.
pub const FIGURE_BOUND: u64 = 1 << 53;

impl Domain {
    /// The name a measurement's `domain` member and a sentence write.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Asan => "asan",
            Self::Qemu => "qemu",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Asan, Self::Qemu]
            .into_iter()
            .find(|domain| domain.name() == name)
    }

    /// The two deadline names of the domain, in the order the lane applies them.
    pub fn deadlines(self) -> [&'static str; 2] {
        DEADLINES
            .iter()
            .find(|(domain, _)| *domain == self)
            .map(|(_, names)| *names)
            .expect("DEADLINES holds a row for each domain")
    }
}

/// The measured figures the domain's deadlines and memory bounds read: each lane builds before it
/// runs, so both peaks stand for both domains.
pub fn figures(domain: Domain) -> Vec<String> {
    let mut names: Vec<String> = domain
        .deadlines()
        .iter()
        .map(|name| format!("{name}_seconds"))
        .collect();
    names.extend(["build_peak_rss_mib", "peak_rss_mib", "cpus", "memory_mib"].map(str::to_owned));
    names
}

/// The numbers [`positive`] admits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kinds {
    /// An integer or a float.
    Numbers,
    Integers,
}

/// Whether `value` is a number of `kinds` above 0. A boolean is a value of its own kind, so `true`
/// fails.
pub fn positive(value: &Value, kinds: Kinds) -> bool {
    match value {
        Value::Integer(integer) => *integer > Integer::from(0_u64),
        Value::Float(float) => kinds == Kinds::Numbers && *float > 0.0,
        _ => false,
    }
}

/// Whether `host` is a record of a nonempty text `machine`, a nonempty list `runners` of nonempty
/// texts, and an `accel` among [`ACCELERATORS`].
pub fn measured_host(host: &Value) -> bool {
    let Value::Object(host) = host else {
        return false;
    };
    let text = |value: &Value| matches!(value, Value::String(text) if !text.is_empty());
    let machine = host.get("machine").is_some_and(text);
    let runners = matches!(
        host.get("runners"),
        Some(Value::Array(runners)) if !runners.is_empty() && runners.iter().all(text)
    );
    let accel = host.get("accel").is_some_and(|accel| {
        ACCELERATORS
            .iter()
            .any(|name| same(&Value::String(Text::from(*name)), accel))
    });
    machine && runners && accel
}

/// The function returns one sentence per validation gap in `domain`'s rule order. For a value
/// that is no record the function returns the one sentence `the measurement is not a record`; for a
/// record missing required members, one sentence listing every missing key. The function compares the
/// build and run peaks with the measured memory only when every figure is positive and below
/// [`FIGURE_BOUND`].
pub fn measurement_gaps(measured: &Value, domain: Domain) -> Vec<Text> {
    let Value::Object(measured) = measured else {
        return vec![Text::from("the measurement is not a record")];
    };
    let figures = figures(domain);
    let missing: Vec<Value> = std::iter::once("domain")
        .chain(figures.iter().map(String::as_str))
        .chain(["host", "date"])
        .filter(|key| measured.get(key).is_none())
        .map(|key| Value::String(Text::from(key)))
        .collect();
    if !missing.is_empty() {
        return vec![text!(
            "the measurement lacks ",
            repr(&Value::Array(missing))
        )];
    }
    let mut gaps = Vec::new();
    let found = member(measured, "domain");
    let expected = Value::String(Text::from(domain.name()));
    if !equal(found, &expected) {
        gaps.push(text!(
            "the measurement is of domain ",
            repr(found),
            ", expected ",
            repr(&expected)
        ));
    }
    let unmeasured: Vec<&str> = figures
        .iter()
        .map(String::as_str)
        .filter(|key| !positive(member(measured, key), Kinds::Numbers))
        .collect();
    for key in &unmeasured {
        gaps.push(text!(
            "the measurement records ",
            *key,
            " as ",
            repr(member(measured, key)),
            "; a positive number is required"
        ));
    }
    let bound = Value::Integer(Integer::from(FIGURE_BOUND));
    let unbounded: Vec<&str> = figures
        .iter()
        .map(String::as_str)
        .filter(|key| {
            !unmeasured.contains(key) && less(member(measured, key), &bound) != Some(true)
        })
        .collect();
    for key in &unbounded {
        gaps.push(text!(
            "the measurement records ",
            *key,
            " as ",
            repr(member(measured, key)),
            "; a figure below ",
            FIGURE_BOUND.to_string(),
            " is required"
        ));
    }
    if unmeasured.is_empty() && unbounded.is_empty() {
        let memory = member(measured, "memory_mib");
        for (key, phase) in [("build_peak_rss_mib", "build"), ("peak_rss_mib", "run")] {
            let peak = member(measured, key);
            if less(memory, peak) == Some(true) {
                gaps.push(text!(
                    "the measured ",
                    phase,
                    " peak ",
                    str_of(peak),
                    " MiB exceeds the measured memory ",
                    str_of(memory),
                    " MiB"
                ));
            }
        }
    }
    if domain == Domain::Qemu {
        let guest = matches!(
            measured.get("guest"),
            Some(Value::Object(guest)) if GUEST_RESOURCES.iter().all(|key| {
                guest.get(key).is_some_and(|value| positive(value, Kinds::Integers))
            })
        );
        if !guest {
            gaps.push(Text::from(
                "the measurement needs positive integer guest cpus, memory_mib and backing_mib",
            ));
        }
        let host = member(measured, "host");
        if !measured_host(host) {
            gaps.push(text!(
                "the measurement names its host as ",
                repr(host),
                "; the guest lane needs a record of its machine, ",
                "its runner registrations and its accelerator"
            ));
        }
    }
    gaps
}

fn member<'a>(measured: &'a Object, key: &str) -> &'a Value {
    measured
        .get(key)
        .expect("the measurement holds each member the presence check names")
}

/// A measurement in which [`measurement_gaps`] finds no gap for the stored domain. A `Basis`
/// guarantees that the figures and `host` are present for the deadline and host rules, and the stored
/// domain names the deadline rules for the validated measurement.
#[derive(Clone, Copy, Debug)]
pub struct Basis<'a> {
    measured: &'a Object,
    domain: Domain,
}

impl<'a> Basis<'a> {
    /// The basis of `measured` for `domain`, or the gaps [`measurement_gaps`] finds, of which there is
    /// at least one.
    pub fn new(measured: &'a Value, domain: Domain) -> Result<Self, Vec<Text>> {
        let gaps = measurement_gaps(measured, domain);
        match measured {
            Value::Object(measured) if gaps.is_empty() => Ok(Self { measured, domain }),
            _ => Err(gaps),
        }
    }

    /// A refused basis reports its first gap with the measurement path.
    pub(super) fn at(
        measured: &'a Value,
        domain: Domain,
        path: &Text,
    ) -> Result<Self, super::Refusal> {
        Self::new(measured, domain).map_err(|gaps| {
            let first = gaps.first().expect("a refused basis holds a gap");
            super::Refusal::Sentence(text!(path, ": ", first))
        })
    }

    pub(super) fn get(&self, key: &str) -> Option<&Value> {
        self.measured.get(key)
    }

    pub fn domain(&self) -> Domain {
        self.domain
    }

    /// The method panics if the basis lacks `key`. [`measurement_gaps`] guarantees the figures,
    /// `domain`, `host` and `date` present.
    pub(super) fn member(&self, key: &str) -> &'a Value {
        member(self.measured, key)
    }
}
