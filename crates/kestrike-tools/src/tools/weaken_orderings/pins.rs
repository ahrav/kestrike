//! The toolchain pins of the copy's workflow and the environment of the loom lane.

use std::ffi::OsString;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::halt::Halt;
use crate::classes::{SPACE, compiled, is_word};
use crate::environ::set;
use crate::genmc::read_text;

/// The pins a report records, in this order, when the workflow names them.
const PINS: [&str; 7] = [
    "STABLE",
    "NIGHTLY",
    "LOOM",
    "HERDTOOLS7",
    "LLVM",
    "KANI",
    "CARGO_FUZZ",
];
/// The pins a run needs, each nonempty.
const REQUIRED_PINS: [&str; 3] = ["STABLE", "NIGHTLY", "LOOM"];
/// Plain, unsilenced Cargo status lines carry the `Compiling` and `Checking` lines that the rebuild
/// evidence reads.
pub(super) const TERM: [(&str, &str); 2] =
    [("CARGO_TERM_COLOR", "never"), ("CARGO_TERM_QUIET", "false")];

static PIN_LINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"(?m)^  ([A-Z0-9_]+): (?:"([^"\n]*)"|'([^'\n]*)'|([^"'#{}]+))[ \t]*(?:#.*)?$"#,
        &SPACE[1..SPACE.len() - 1]
    ))
});

/// A bare value that YAML's core schema reads as no text: a null, a boolean, an integer or a
/// floating-point number, each in the forms that schema gives it.
static TYPED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(concat!(
        r"^(?:~|null|Null|NULL|true|True|TRUE|false|False|FALSE",
        r"|[-+]?[0-9]+|0o[0-7]+|0x[0-9a-fA-F]+",
        r"|[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)(?:[eE][-+]?[0-9]+)?",
        r"|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$",
    ))
});

/// The ordered pins of a workflow.
pub(crate) type Pins = Vec<(String, String)>;

/// `scalars` reads the scalars of the top-level `env` mapping of the workflow `text`, ahead of its first
/// `\njobs:`: each name with its value, bare or in matched quotes, a later line of a name taking its
/// value, in the order of the names' first lines. The mapping is the lines behind the first line that
/// holds the key `env:` at column 0 with nothing behind it but blanks and a comment, up to the next line
/// that holds anything but a comment at column 0; a line ends at a line feed or a carriage return. A
/// line in a pin's form outside the mapping, in a block scalar of another key among them, is none it
/// reads. A name whose line holds its value in another form, with an unmatched quote or with white space
/// outside quotes, is none it returns.
///
/// # Errors
///
/// A line of the mapping holds a bare value that YAML's core schema reads as a null, a boolean or a
/// number, by [`TYPED`]. The hosted workflow reads a bare value by that schema, so its jobs get what the
/// value's type prints, which need not be the text written, as for a version written `25.10`. The reader
/// hands no such value on as its text, and models no type's printing. The error opens with `states`,
/// names the line's name and its value, and asks for quotes; a caller puts the workflow's name ahead of
/// it. A value in quotes is a text to both readers, and so is a bare value of any other form.
pub(crate) fn scalars(text: &str) -> Result<Pins, String> {
    let block = text.split_once("\njobs:").map_or(text, |(block, _)| block);
    let opens = |line: &&str| {
        line.strip_prefix("env:").is_some_and(|rest| {
            let said = rest.trim_start_matches([' ', '\t']);
            said.is_empty() || (said.starts_with('#') && said.len() < rest.len())
        })
    };
    let within = |line: &&str| line.is_empty() || line.starts_with([' ', '\t', '#']);
    let mapping = block.split(['\n', '\r']).skip_while(|line| !opens(line));
    let mapping = mapping.skip(1).take_while(within);
    let mut pins: Pins = Vec::new();
    for found in mapping.filter_map(|line| PIN_LINE.captures(line)) {
        let name = &found[1];
        if let Some(bare) = found.get(4).filter(|bare| TYPED.is_match(bare.as_str())) {
            return Err(format!(
                "states {name} as the bare value {}, which YAML reads as a number, a boolean or a null and not as the text written: write it in quotes",
                bare.as_str()
            ));
        }
        let value = (2..=4)
            .find_map(|group| found.get(group))
            .map_or("", |value| value.as_str());
        match pins.iter_mut().find(|(held, _)| held == name) {
            Some(pin) => pin.1 = value.to_owned(),
            None => pins.push((name.to_owned(), value.to_owned())),
        }
    }
    Ok(pins)
}

/// `workflow_pins` reads the pins of the workflow's top-level `env` block in `copy`, as [`scalars`] reads
/// that block; it returns those of [`PINS`] in that order.
///
/// # Errors
///
/// A refusal of exit 2 for a missing or empty pin of [`REQUIRED_PINS`] and for a bare value that
/// [`scalars`] refuses, and a failure for a workflow that cannot be read as UTF-8.
pub(super) fn workflow_pins(copy: &Path) -> Result<Pins, Halt> {
    let path = copy.join(".github/workflows/agent-checks.yml");
    let text =
        read_text(&path).map_err(|error| Halt::failed(format!("{}: {error}", path.display())))?;
    let untexted = |reason: String| Halt::stop(2, format!("the workflow's env block {reason}"));
    let pins = scalars(&text).map_err(untexted)?;
    let get = |name: &str| {
        pins.iter()
            .find(|(held, _)| held == name)
            .map(|(_, value)| value)
    };
    let missing: Vec<&str> = REQUIRED_PINS
        .into_iter()
        .filter(|name| get(name).is_none_or(String::is_empty))
        .collect();
    if !missing.is_empty() {
        return Err(Halt::stop(
            2,
            format!(
                "the workflow's env block names no {} pin",
                missing.join(", ")
            ),
        ));
    }
    Ok(PINS
        .into_iter()
        .filter_map(|name| get(name).map(|value| (name.to_owned(), value.clone())))
        .collect())
}

/// `pin` is the value of `name` among `pins`, which hold every pin of [`REQUIRED_PINS`].
pub(super) fn pin<'p>(pins: &'p Pins, name: &str) -> &'p str {
    pins.iter()
        .find(|(held, _)| held == name)
        .map_or("", |(_, value)| value)
}

/// `shaping` holds for the environment form of a compiler, wrapper, target, runner, flag, profile or
/// output-directory override, or a `LOOM_*` variable, which the loom tests build without; a final line
/// feed of the name is passed over, and `CARGO_BUILD_JOBS` stays.
pub(super) fn shaping(name: &OsString) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let name = name.strip_suffix('\n').unwrap_or(name);
    const EXACT: [&str; 7] = [
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "RUSTFLAGS",
        "RUSTDOCFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_ENCODED_RUSTDOCFLAGS",
    ];
    if EXACT.contains(&name) {
        return true;
    }
    let word = |rest: &str| !rest.is_empty() && rest.chars().all(is_word);
    if let Some(rest) = name.strip_prefix("CARGO_BUILD_") {
        return rest != "JOBS" && word(rest);
    }
    ["CARGO_TARGET_", "CARGO_PROFILE_", "LOOM_"]
        .into_iter()
        .any(|prefix| name.strip_prefix(prefix).is_some_and(word))
}

/// The variable that sets the codegen units of a release build.
pub(super) const UNITS: &str = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS";

/// The codegen units of the loom tests' release build of the library test target, as
/// `LIBRARY_TEST_UNITS` of `scripts/rust-lane.sh` sets them for the loom lane: the release profile's one
/// unit does not fit this target's compiler into a build runner's memory.
pub(super) const LIBRARY_TEST_UNITS: &str = "16";

/// `lane_env` is the loom lane's environment: `environ` without each name [`shaping`] holds, then the
/// pins, [`TERM`], `RUSTFLAGS="--cfg loom"`, [`UNITS`] at [`LIBRARY_TEST_UNITS`], and `CARGO_TARGET_DIR`
/// and `CARGO_BUILD_BUILD_DIR` at `work/target-loom`, each set as [`crate::environ::set`] sets it.
pub(super) fn lane_env(
    environ: &[(OsString, OsString)],
    work: &Path,
    pins: &Pins,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = environ
        .iter()
        .filter(|(name, _)| !shaping(name))
        .cloned()
        .collect();
    let target = work.join("target-loom").into_os_string();
    overlay(&mut env, pins);
    for (name, value) in [
        ("RUSTFLAGS", OsString::from("--cfg loom")),
        (UNITS, OsString::from(LIBRARY_TEST_UNITS)),
        ("CARGO_TARGET_DIR", target.clone()),
        ("CARGO_BUILD_BUILD_DIR", target),
    ] {
        set(&mut env, name, value);
    }
    env
}

/// `overlay` sets the pins and [`TERM`] in `env`, each as [`crate::environ::set`] sets it.
pub(super) fn overlay(env: &mut Vec<(OsString, OsString)>, pins: &Pins) {
    for (name, value) in pins {
        set(env, name, OsString::from(value));
    }
    for (name, value) in TERM {
        set(env, name, OsString::from(value));
    }
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
