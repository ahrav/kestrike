use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::bound::Input;
use super::run_lines::json_string;

const SELECTOR: &str = "KESTRIKE_DEVICE_ACCEPTANCE";
const NO_IOMMU: &str = "KESTRIKE_ALLOW_NO_IOMMU";
const SECONDS: &str = "KESTRIKE_SOAK_SECONDS";
const SEED: &str = "KESTRIKE_SOAK_SEED";

const INPUT_NAMES: [&str; 14] = [
    "KESTRIKE_MAPPINGS",
    "KESTRIKE_SOAK_RECEIPT",
    "KESTRIKE_N_REG",
    "KESTRIKE_N_RESV",
    "KESTRIKE_T_REPORT",
    "KESTRIKE_T_PA",
    "KESTRIKE_N_RETRY",
    "KESTRIKE_SERVING_WINDOW_US",
    "KESTRIKE_REPORT_PERIOD_US",
    "KESTRIKE_CLOCK_ERROR_US",
    SECONDS,
    SEED,
    NO_IOMMU,
    SELECTOR,
];

const BOTH_MODES: [&str; 3] = ["KESTRIKE_MAPPINGS", NO_IOMMU, SELECTOR];

const PATHS: [&str; 2] = ["KESTRIKE_MAPPINGS", "KESTRIKE_SOAK_RECEIPT"];

/// The most bytes that a path's text takes in the receipt, each byte escaped and then written as JSON. Two paths at
/// this bound leave the receipt's first write, the inputs' line and the run line, inside the 4,096 bytes of room that
/// its open asks for.
const PATH_BYTES: usize = 512;

const NEAR: usize = 2;

const LONGEST: usize = {
    let mut longest = 0;
    let mut index = 0;
    while index < INPUT_NAMES.len() {
        if INPUT_NAMES[index].len() > longest {
            longest = INPUT_NAMES[index].len();
        }
        index += 1;
    }
    longest
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Misspelled {
    given: OsString,
    inputs: Vec<&'static str>,
}

impl std::fmt::Display for Misspelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let encoding = match self.given.to_str() {
            Some(_) => "",
            None => ", a name that is not UTF-8,",
        };
        write!(
            f,
            "{}{encoding} is set and is no input of this command; the nearest input by spelling is {}",
            self.given.as_bytes().escape_ascii(),
            self.inputs.join(" or ")
        )
    }
}

fn misspelled<I, N>(names: I) -> Option<Misspelled>
where
    I: IntoIterator<Item = N>,
    N: AsRef<OsStr>,
{
    names.into_iter().find_map(|name| {
        let given = name.as_ref();
        if INPUT_NAMES.iter().any(|input| given == *input) {
            return None;
        }
        let near = INPUT_NAMES.map(|input| edits(given.as_bytes(), input.as_bytes()));
        let least = near.iter().flatten().min()?;
        let nearest = INPUT_NAMES.iter().zip(&near);
        Some(Misspelled {
            given: given.to_owned(),
            inputs: nearest
                .filter(|(_, edits)| edits.as_ref() == Some(least))
                .map(|(input, _)| *input)
                .collect(),
        })
    })
}

fn edits(given: &[u8], input: &[u8]) -> Option<usize> {
    if given.len().abs_diff(input.len()) > NEAR {
        return None;
    }
    let mut table = [[given.len() + input.len(); LONGEST + 2]; LONGEST + NEAR + 2];
    for (row, line) in table[1..].iter_mut().take(given.len() + 1).enumerate() {
        line[1] = row;
    }
    for (column, cell) in table[1][1..].iter_mut().take(input.len() + 1).enumerate() {
        *cell = column;
    }
    let mut rows_of = [0; 256];
    for (row, byte) in given.iter().map(u8::to_ascii_uppercase).enumerate() {
        let mut column_of = 0;
        for (column, &other) in input.iter().enumerate() {
            let (above, left) = (rows_of[usize::from(other)], column_of);
            let exchanged = table[above][left] + (row - above) + 1 + (column - left);
            let replaced = table[row + 1][column + 1] + usize::from(byte != other);
            let inserted = table[row + 1][column + 2].min(table[row + 2][column + 1]) + 1;
            table[row + 2][column + 2] = exchanged.min(replaced).min(inserted);
            if byte == other {
                column_of = column + 1;
            }
        }
        rows_of[usize::from(byte)] = row + 1;
    }
    Some(table[given.len() + 1][input.len() + 1]).filter(|&edits| edits <= NEAR)
}

pub fn environment_refusal<I, N>(names: I) -> Option<String>
where
    I: IntoIterator<Item = N>,
    N: AsRef<OsStr>,
{
    let names: Vec<N> = names.into_iter().collect();
    if let Some(misspelled) = misspelled(&names) {
        return Some(misspelled.to_string());
    }
    let set = |input: &str| names.iter().any(|name| name.as_ref() == input);
    if !set(SELECTOR) {
        return None;
    }
    let beside = INPUT_NAMES
        .into_iter()
        .find(|input| !BOTH_MODES.contains(input) && set(input))?;
    Some(format!(
        "{SELECTOR} is set beside {beside}, an input of the soak run; the device acceptance mode takes {} and {NO_IOMMU} alone, so unset {SELECTOR} for a soak run or the soak run's inputs for the device acceptance mode",
        BOTH_MODES[0]
    ))
}

/// Whether the environment holds no input of the program.
pub fn none_given(read: impl Fn(&'static str) -> Option<OsString>) -> bool {
    INPUT_NAMES.into_iter().all(|name| read(name).is_none())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Given<T> {
    pub value: T,
    pub given: bool,
}

pub fn no_iommu(value: Option<&OsStr>) -> Given<bool> {
    Given {
        value: value.is_some_and(|value| value == "1"),
        given: value.is_some(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InForce {
    mode: &'static str,
    revision: Option<&'static str>,
    inputs: Vec<(&'static str, Taken)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Taken {
    Number(Given<u64>),
    Switch(Given<bool>),
    Path(String),
}

/// The absolute form of `given`, with no link resolved, each byte in the one form that `escape_ascii` gives it. A cut
/// path ends in a mark with the whole path's count of bytes and its digest, and a relative path that the host gives no
/// absolute form in a mark of its own. A path whose own bytes spell a cut mark behind as much text passes
/// [`PATH_BYTES`] and is cut itself, so two paths never read alike.
pub(super) fn shown(given: &OsStr) -> String {
    let (path, relative) = absolute(given);
    let bytes = path.as_os_str().as_bytes();
    let mut written = 0;
    let fits = |byte: &&u8| {
        written += json_string(&byte.escape_ascii().to_string()).len() - 2;
        written <= PATH_BYTES
    };
    let kept = bytes.iter().take_while(fits).count();
    let text = bytes[..kept].escape_ascii();
    if kept == bytes.len() {
        return format!("{text}{relative}");
    }
    let digest: String = (Sha256::digest(bytes).iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let whole = bytes.len();
    format!("{text} [cut from {whole} bytes, SHA-256 {digest}]{relative}")
}

/// The path of [`shown`] with no cut, for a line whose reader has to find the file.
pub(super) fn whole(given: &OsStr) -> String {
    let (path, relative) = absolute(given);
    format!("{}{relative}", path.as_os_str().as_bytes().escape_ascii())
}

fn absolute(given: &OsStr) -> (PathBuf, &'static str) {
    let made = std::path::absolute(given);
    let relative = made.as_ref().map_or(" [no absolute form]", |_| "");
    (made.unwrap_or_else(|_| given.into()), relative)
}

impl InForce {
    pub fn soak(
        revision: Option<&'static str>,
        seconds: Given<u64>,
        seed: Given<u64>,
        no_iommu: Given<bool>,
        bound: impl Fn(&'static str) -> Option<OsString>,
    ) -> Self {
        let mut inputs = vec![
            (SECONDS, Taken::Number(seconds)),
            (SEED, Taken::Number(seed)),
            (NO_IOMMU, Taken::Switch(no_iommu)),
        ];
        inputs.extend(Input::ALL.into_iter().filter_map(|input| {
            let value = crate::bind::canonical_number(bound(input.name())?.as_bytes())?;
            Some((input.name(), Taken::Number(Given { value, given: true })))
        }));
        inputs.extend(
            (PATHS.into_iter()).filter_map(|name| Some((name, Taken::Path(shown(&bound(name)?))))),
        );
        Self {
            mode: "soak",
            revision: Some(revision.unwrap_or(crate::version::UNRECORDED)),
            inputs,
        }
    }

    pub(super) fn acceptance(no_iommu: Given<bool>) -> Self {
        Self {
            mode: "acceptance",
            revision: None,
            inputs: vec![(NO_IOMMU, Taken::Switch(no_iommu))],
        }
    }

    pub(crate) fn receipt_line(&self) -> String {
        let inputs: Vec<String> = self
            .inputs
            .iter()
            .map(|(name, taken)| {
                let (value, given) = match taken {
                    Taken::Number(taken) => (taken.value.to_string(), taken.given),
                    Taken::Switch(taken) => (taken.value.to_string(), taken.given),
                    Taken::Path(path) => (json_string(path), true),
                };
                format!("\"{name}\": {{\"value\": {value}, \"given\": {given}}}")
            })
            .collect();
        let revision = self.revision.map_or_else(String::new, |revision| {
            format!("\"revision\": {}, ", json_string(revision))
        });
        format!(
            "{{\"envelope\": {{\"version\": 1, \"section\": \"inputs\"}}, \"inputs\": {{\"mode\": \"{}\", {revision}{}}}}}\n",
            self.mode,
            inputs.join(", ")
        )
    }
}

impl std::fmt::Display for InForce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "inputs in force: mode {}", self.mode)?;
        for (name, taken) in &self.inputs {
            let (value, given) = match taken {
                Taken::Number(taken) => (taken.value.to_string(), taken.given),
                Taken::Switch(taken) => (
                    if taken.value { "on" } else { "off" }.to_owned(),
                    taken.given,
                ),
                Taken::Path(path) => (format!("\"{path}\""), true),
            };
            let source = if given { "given" } else { "default" };
            write!(f, "; {name}={value} ({source})")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "inputs_tests.rs"]
pub(super) mod tests;
