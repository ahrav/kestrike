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
pub(crate) const TERM: [(&str, &str); 2] =
    [("CARGO_TERM_COLOR", "never"), ("CARGO_TERM_QUIET", "false")];

/// A line of the `env` mapping that is an entry: two spaces, a name, a colon, one space and one
/// value, in double quotes with no backslash, in single quotes, or bare with no quote, no `#`
/// and no white space, and behind the value nothing but blanks or a comment behind a blank.
static PIN_LINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"^  ([A-Z0-9_]+): (?:"([^"\\\n]*)"|'([^'\n]*)'|([^"'#{}]+))(?:[ \t]+#.*|[ \t]*)$"#,
        &SPACE[1..SPACE.len() - 1]
    ))
});

/// The names that no line behind `jobs:` may state again: the pins of [`PINS`], the four of the
/// native install that the command `verify-receipts row` takes from the workflow, and
/// `RUSTUP_TOOLCHAIN`, by which a job or a step runs under another toolchain than `STABLE`
/// names. The name stands as a key: at a line's start or behind a character that is no part of
/// a name and no `$`, bare with its colon and a blank or the line's end behind it, or with a
/// closing quote and its colon behind it, whatever follows the colon: behind a quoted key a
/// flow mapping takes a value with no blank between, as `{"STABLE":"1.80.0"}`. The name is a
/// key as well behind a `?` that is its line's first mark, bare or in quotes, with nothing
/// behind it but blanks or a comment behind a blank: YAML's explicit key, whose value stands
/// behind a `:` on the next line. The first group holds the name of a key with its colon and
/// the second the name of an explicit key.
static OVERRIDE: LazyLock<Regex> = LazyLock::new(|| {
    let names = PINS.iter().chain(&NATIVE).copied();
    let names: Vec<&str> = names.chain([TOOLCHAIN]).collect();
    let names = names.join("|");
    compiled(&format!(
        r#"(?:^|[^A-Za-z0-9_$])({names})(?:["'][ \t]*:|[ \t]*:(?:[ \t]|$))|^[ \t]*\?[ \t]+["']?({names})["']?(?:[ \t]+#.*|[ \t]*)$"#
    ))
});
/// The pins of the native install, which the command `verify-receipts row` reads beside
/// `STABLE` and `NIGHTLY`.
pub(crate) const NATIVE: [&str; 4] = ["SPDK_VERSION", "DPDK_VERSION", "SPDK_COMMIT", "DPDK_COMMIT"];
/// The variable by which rustup takes a toolchain over the one a command line names, and the
/// one entry of it that hands a job the workflow's own `STABLE`.
const TOOLCHAIN: &str = "RUSTUP_TOOLCHAIN";
const TOOLCHAIN_OWN: &str = "RUSTUP_TOOLCHAIN: ${{ env.STABLE }}";

/// `heads_jobs` holds for a line that opens with the key `jobs` and its colon, with blanks
/// between the two or with none: YAML takes a key's colon behind blanks as behind none.
fn heads_jobs(line: &str) -> bool {
    let behind = line.strip_prefix("jobs");
    behind.is_some_and(|behind| behind.trim_start_matches([' ', '\t']).starts_with(':'))
}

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
/// line feed behind which a line opens with the key `jobs` and its colon ([`heads_jobs`]): each name with its value, bare or in matched quotes, a later line of a name taking its
/// value, in the order of the names' first lines. The mapping is the lines behind the first line that
/// holds the key `env:` at column 0 with nothing behind it but blanks and a comment, up to the next line
/// that holds anything but a comment at column 0; a line ends at a line feed or a carriage return. A
/// line in a pin's form outside the mapping, in a block scalar of another key among them, is none it
/// reads. Each line of the mapping is blank, a comment or an entry of [`PIN_LINE`], so no line it takes
/// as an entry is a part of a value that YAML reads over several lines.
///
/// It reads lines and no YAML, and refuses what it cannot hold to the hosted reading. What it still
/// takes where the hosted workflow may read otherwise: a line `env:` at column 0 that a lenient YAML
/// reader takes as the continuation of an earlier key's quoted value; a bare value that opens with
/// `[`, `{`, `@`, `%` or a backquote, is `-` or `?` alone or ends in `:`, which YAML reads as a
/// collection or refuses; a name stated twice,
/// of which it takes the later; a workflow that states its jobs under a quoted key, behind which it
/// scans nothing; and a key behind `jobs:` that double quotes spell with an escape, which names a pin
/// to YAML and to the scan no name. A job that sets a pin by a file of the step (`GITHUB_ENV`) or in its script, and a pin
/// set in a reusable workflow or an action, are no line the scan reads.
///
/// # Errors
///
/// Each error opens with a verb, and a caller puts the workflow's name ahead of it.
///
/// A line of the mapping is neither blank, a comment nor an entry of [`PIN_LINE`]: an entry at another
/// indentation than two spaces, a name in other characters, a value that goes on over lines, in
/// unmatched quotes, of two words or behind more than one space, a double-quoted value with a
/// backslash, whose escape YAML decodes, and a `#` with no blank ahead of it, which YAML reads as a
/// part of the value. The error opens with `states no` and the line's name where the line holds a name
/// and its colon at two spaces, so that a pin in a form the reader does not take is refused by its
/// name, and with `holds the line` otherwise; it shows the line.
///
/// A line of the mapping holds a bare value that YAML's core schema reads as a null, a boolean or a
/// number, by [`TYPED`]. The hosted workflow reads a bare value by that schema, so its jobs get what the
/// value's type prints, which need not be the text written, as for a version written `25.10`. The reader
/// hands no such value on as its text, and models no type's printing. The error opens with `states`,
/// names the line's name and its value, and asks for quotes. So does the error for a bare value that
/// opens with `|`, `>`, `*`, `&` or `!`, by which YAML reads a block of the lines below, an alias, an
/// anchor or a tag. A value in quotes is a text to both readers, and so is a bare value of any other
/// form.
///
/// A line behind the first line that opens with the key `jobs` and its colon, by [`heads_jobs`], names a key of [`OVERRIDE`]: a job or a step
/// that sets the name runs under that value and not under the mapping's. One line passes, by its exact
/// text behind blanks: [`TOOLCHAIN_OWN`], which restates the top-level `STABLE` and overrides nothing;
/// every other value of that name is refused, the same one in quotes or with a comment among them. The
/// scan reads lines and no mapping: it passes over a line that is blank or a comment, and refuses the
/// name as a key in a script's text and behind a value on its line as well. The
/// error opens with `is overridden` and shows the line and the name.
pub(crate) fn scalars(text: &str) -> Result<Pins, String> {
    let header = text.match_indices("\njobs");
    let header = header
        .map(|(at, _)| at)
        .find(|at| heads_jobs(&text[at + 1..]));
    let block = header.map_or(text, |at| &text[..at]);
    let opens = |line: &&str| {
        line.strip_prefix("env:").is_some_and(|rest| {
            let said = rest.trim_start_matches([' ', '\t']);
            said.is_empty() || (said.starts_with('#') && said.len() < rest.len())
        })
    };
    let within = |line: &&str| line.is_empty() || line.starts_with([' ', '\t', '#']);
    let mapping = block.split(['\n', '\r']).skip_while(|line| !opens(line));
    let mapping = mapping.skip(1).take_while(within);
    let entry = |line: &&str| {
        let said = line.trim_start_matches([' ', '\t']);
        !said.is_empty() && !said.starts_with('#')
    };
    let mut pins: Pins = Vec::new();
    for line in mapping.filter(entry) {
        let Some(found) = PIN_LINE.captures(line) else {
            let name = line
                .strip_prefix("  ")
                .and_then(|rest| rest.split_once(':'));
            let named = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
            let name = name.filter(|(name, _)| !name.is_empty() && name.chars().all(named));
            let opening = match name {
                Some((name, _)) => {
                    format!("states no {name} in a form the reader takes: its line {line:?} is")
                }
                None => format!("holds the line {line:?}, which is"),
            };
            return Err(format!(
                "{opening} neither blank, a comment nor an entry at two spaces of a name and one value, bare, in single quotes or in double quotes with no backslash, with nothing behind it but a comment behind a blank"
            ));
        };
        let name = &found[1];
        let bare = found.get(4).map(|bare| bare.as_str());
        let read = match bare {
            Some(bare) if TYPED.is_match(bare) => Some("as a number, a boolean or a null"),
            Some(bare) if bare.starts_with(['|', '>', '*', '&', '!']) => {
                Some("by its first character as a block, an alias, an anchor or a tag")
            }
            _ => None,
        };
        if let (Some(bare), Some(read)) = (bare, read) {
            return Err(format!(
                "states {name} as the bare value {bare}, which YAML reads {read} and not as the text written: write it in quotes"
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
    let jobs = text.split(['\n', '\r']);
    let jobs = jobs.skip_while(|line| !heads_jobs(line)).filter(entry);
    for line in jobs.filter(|line| line.trim_matches([' ', '\t']) != TOOLCHAIN_OWN) {
        if let Some(found) = OVERRIDE.captures(line) {
            let name = found.get(1).or_else(|| found.get(2));
            let name = name.map_or("", |name| name.as_str());
            return Err(format!(
                "is overridden behind jobs: by the line {line:?}, which names {name}: a job or a step that sets it runs under that value and not under the mapping's"
            ));
        }
    }
    Ok(pins)
}

/// `workflow_pins` reads the pins of the workflow's top-level `env` block in `copy`, as [`scalars`] reads
/// that block; it returns those of [`PINS`] in that order.
///
/// # Errors
///
/// A refusal of exit 2 for a missing or empty pin of [`REQUIRED_PINS`] and for each workflow that
/// [`scalars`] refuses: a line of the mapping that is no entry, a bare value that YAML reads as no
/// text, and a pin stated again behind `jobs:`. A failure for a workflow that cannot be read as UTF-8.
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

/// The variable that sets the link-time optimization of a release build.
pub(super) const LTO: &str = "CARGO_PROFILE_RELEASE_LTO";

/// The LTO setting of the same build, as `LIBRARY_TEST_LTO` of `scripts/rust-lane.sh` sets it.
pub(super) const LIBRARY_TEST_LTO: &str = "false";

/// `lane_env` is the loom lane's environment: `environ` without each name [`shaping`] holds, then the
/// pins, [`TERM`], `RUSTFLAGS="--cfg loom"`, [`UNITS`] at [`LIBRARY_TEST_UNITS`], [`LTO`] at
/// [`LIBRARY_TEST_LTO`], and `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` at `work/target-loom`, each
/// set as [`crate::environ::set`] sets it.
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
        (LTO, OsString::from(LIBRARY_TEST_LTO)),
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
