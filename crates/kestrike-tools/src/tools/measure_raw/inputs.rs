//! `Inputs::read` constructs a raw measure's `Inputs` from `KESTRIKE_CELL_*` environment
//! variables. `Inputs::read` validates path strings during construction. Each path in `Inputs` is
//! absolute UTF-8.

use std::ffi::OsString;

use crate::measure::fio;

pub(super) const CLASSES: [&str; 4] = ["baseline", "noise", "characterization", "candidate"];
pub(super) const LIMIT_MAX_S: u64 = 604_800;
const RUN_MAX_BYTES: usize = 64;
const COMMIT_DIGITS: usize = 40;

/// The variables every measure needs, in the order the usage text lists them.
const REQUIRED: [&str; 10] = [
    "KESTRIKE_CELL_RUN",
    "KESTRIKE_CELL_CLASS",
    "KESTRIKE_CELL_COMMIT",
    "KESTRIKE_CELL_DEVICE",
    "KESTRIKE_CELL_BYTES",
    "KESTRIKE_CELL_STATE",
    "KESTRIKE_CELL_LIMIT_S",
    "KESTRIKE_CELL_WORKLOAD",
    "KESTRIKE_CELL_FIO",
    "KESTRIKE_CELL_TOOLS",
];

/// `Lookup` returns the value of one environment variable, or `None` where it is unset.
pub(super) type Lookup<'l> = &'l dyn Fn(&str) -> Option<OsString>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Inputs {
    run: String,
    class: String,
    commit: String,
    device: String,
    bytes: u64,
    state: String,
    limit_s: u64,
    workload: String,
    fio: String,
    tools: String,
    targets: Option<String>,
}

fn text(lookup: Lookup<'_>, name: &str) -> Result<Option<String>, String> {
    match lookup(name) {
        None => Ok(None),
        Some(value) => match value.into_string() {
            Ok(value) => Ok(Some(value)),
            Err(_) => Err(format!("{name} is not UTF-8")),
        },
    }
}

fn required(lookup: Lookup<'_>, name: &str) -> Result<String, String> {
    text(lookup, name)?.ok_or_else(|| format!("{name} is unset"))
}

fn absolute(name: &str, value: String) -> Result<String, String> {
    match value.starts_with('/') {
        true => Ok(value),
        false => Err(format!("{name} {value:?} is no absolute path")),
    }
}

fn number(name: &str, value: &str) -> Result<u64, String> {
    let digits = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
    let read = match digits {
        true => value.parse::<u64>().ok(),
        false => None,
    };
    read.ok_or_else(|| format!("{name} {value:?} is no whole number of 64 bits in decimal digits"))
}

impl Inputs {
    /// Reads the variables through `lookup`. Where more than one variable of [`REQUIRED`] is unset,
    /// the one refusal names each of them, ahead of every check of a value's form, so one start
    /// tells its caller every variable that is still to set.
    pub(super) fn read(lookup: Lookup<'_>) -> Result<Inputs, String> {
        let unset = REQUIRED.into_iter().filter(|name| lookup(name).is_none());
        if let [first @ .., last] = &unset.collect::<Vec<_>>()[..]
            && !first.is_empty()
        {
            return Err(format!("{} and {last} are unset", first.join(", ")));
        }
        let path = |name: &str| required(lookup, name).and_then(|value| absolute(name, value));
        let run = required(lookup, "KESTRIKE_CELL_RUN")?;
        let named = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-');
        if run.is_empty() || run.len() > RUN_MAX_BYTES || !run.bytes().all(named) {
            return Err(format!(
                "KESTRIKE_CELL_RUN {run:?} is not 1 to {RUN_MAX_BYTES} of A-Z a-z 0-9 . _ -"
            ));
        }
        let class = required(lookup, "KESTRIKE_CELL_CLASS")?;
        if !CLASSES.contains(&class.as_str()) {
            return Err(format!(
                "KESTRIKE_CELL_CLASS {class:?} is none of {CLASSES:?}"
            ));
        }
        let commit = required(lookup, "KESTRIKE_CELL_COMMIT")?;
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        if commit.len() != COMMIT_DIGITS || !commit.bytes().all(hex) {
            return Err(format!(
                "KESTRIKE_CELL_COMMIT {commit:?} is not {COMMIT_DIGITS} lowercase hexadecimal digits"
            ));
        }
        let device = path("KESTRIKE_CELL_DEVICE")?;
        if fio::device_word(&device).is_none() {
            return Err(format!(
                "KESTRIKE_CELL_DEVICE {device:?} gives fio no word that names one device"
            ));
        }
        let bytes = required(lookup, "KESTRIKE_CELL_BYTES")?;
        let bytes = number("KESTRIKE_CELL_BYTES", &bytes)?;
        let limit = required(lookup, "KESTRIKE_CELL_LIMIT_S")?;
        let limit_s = number("KESTRIKE_CELL_LIMIT_S", &limit)?;
        if !(1..=LIMIT_MAX_S).contains(&limit_s) {
            return Err(format!(
                "KESTRIKE_CELL_LIMIT_S {limit_s} is outside 1 to {LIMIT_MAX_S}"
            ));
        }
        let targets = match text(lookup, "KESTRIKE_CELL_TARGETS")? {
            Some(value) => Some(absolute("KESTRIKE_CELL_TARGETS", value)?),
            None => None,
        };
        match (class.as_str(), &targets) {
            ("candidate", None) => {
                return Err(
                    "KESTRIKE_CELL_TARGETS is unset, and the class candidate takes a targets file"
                        .to_owned(),
                );
            }
            ("candidate", Some(_)) | (_, None) => {}
            (class, Some(_)) => {
                return Err(format!(
                    "KESTRIKE_CELL_TARGETS is set, and the class {class} takes no targets file"
                ));
            }
        }
        Ok(Inputs {
            run,
            class,
            commit,
            device,
            bytes,
            state: path("KESTRIKE_CELL_STATE")?,
            limit_s,
            workload: path("KESTRIKE_CELL_WORKLOAD")?,
            fio: path("KESTRIKE_CELL_FIO")?,
            tools: path("KESTRIKE_CELL_TOOLS")?,
            targets,
        })
    }

    pub(super) fn run(&self) -> &str {
        &self.run
    }

    pub(super) fn class(&self) -> &str {
        &self.class
    }

    pub(super) fn commit(&self) -> &str {
        &self.commit
    }

    pub(super) fn device(&self) -> &str {
        &self.device
    }

    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(super) fn state(&self) -> &str {
        &self.state
    }

    pub(super) fn limit_s(&self) -> u64 {
        self.limit_s
    }

    pub(super) fn workload(&self) -> &str {
        &self.workload
    }

    pub(super) fn fio(&self) -> &str {
        &self.fio
    }

    pub(super) fn tools(&self) -> &str {
        &self.tools
    }

    pub(super) fn targets(&self) -> Option<&str> {
        self.targets.as_deref()
    }
}

#[cfg(test)]
#[path = "inputs_tests.rs"]
pub(super) mod tests;
