//! The Verus judge's declaration check: the shape `verification/verus/expected.json` holds before any
//! command reads its pins, its command, its sources or its count. [`check_declaration`] applies its
//! rules in one fixed order and returns the refusal of the first rule the declaration breaks.

use std::fmt;
use std::path::Path;

use crate::genmc::input::parse_json;
use crate::genmc::refusal::{Code, Error, Refusal, tool_failure};
use crate::genmc::sources::read_text;
use crate::json::{Integer, Value};
use crate::text::{Text, is_line_break};

/// The options the declared command may pass, each with whether it takes a value. Verus reads the
/// argument behind a bare value option as that option's value whatever it spells, so
/// [`check_declaration`] rejects a value that starts with `-`, which keeps `--no-cheating` a flag.
pub const OPTIONS: [(&str, bool); 7] = [
    ("--crate-type", true),
    ("--crate-name", true),
    ("--edition", true),
    ("--emit", true),
    ("--out-dir", true),
    ("--compile", false),
    ("--no-cheating", false),
];

/// The members of the declaration's `verus` object that each hold a string.
pub const PINS: [&str; 6] = [
    "install",
    "version",
    "commit",
    "toolchain",
    "platform",
    "z3",
];

/// The one operand [`check_declaration`] admits in the declared command.
const ROOT: &str = "src/lib.rs";

/// The deepest nesting of arrays and objects that the Verus judge reads in its declaration and in an
/// install's `version.json`.
pub const NESTING: usize = 256;

/// `read_within` reads the JSON document at `path` whole and parses it, and then refuses a document
/// whose text opens arrays and objects deeper than [`NESTING`] levels outside its strings, the
/// outermost counting as level 1. The count runs over the text, so a member that a repeated key later
/// replaces counts as well.
///
/// # Errors
///
/// `read_within` returns the tool failure `unreadable <path>: <error>` when `read_text` fails or
/// `parse_json` returns `Error::Value`, propagates every other error of `parse_json`, and returns
/// [`Error::Runtime`] with `<path> nests deeper than 256 levels`.
pub fn read_within(path: &Path) -> Result<Value, Error> {
    let unreadable =
        |error: &dyn fmt::Display| tool_failure(format!("unreadable {}: {error}", path.display()));
    let text = read_text(path).map_err(|error| unreadable(&error))?;
    let value = match parse_json(&text) {
        Err(Error::Value(error)) => return Err(unreadable(&error)),
        parsed => parsed?,
    };
    if nesting(&text) > NESTING {
        return Err(Error::Runtime(format!(
            "{} nests deeper than {NESTING} levels",
            Text::from_os(path.as_os_str())
        )));
    }
    Ok(value)
}

/// `nesting` is the deepest level of arrays and objects that `text`, a JSON document that parses,
/// opens outside its strings.
pub(super) fn nesting(text: &str) -> usize {
    let (mut level, mut deepest, mut quoted, mut escaped) = (0_usize, 0_usize, false, false);
    for byte in text.bytes() {
        match (quoted, escaped, byte) {
            (true, true, _) => escaped = false,
            (true, false, b'\\') => escaped = true,
            (true, false, b'"') | (false, _, b'"') => quoted = !quoted,
            (false, _, b'[' | b'{') => {
                level += 1;
                deepest = deepest.max(level);
            }
            (false, _, b']' | b'}') => level = level.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// `source_names` returns the declaration's `sources` where `expected` is an object whose `sources` is
/// an array of strings that hold no NUL, and `None` for every other shape.
pub fn source_names(expected: &Value) -> Option<Vec<&Text>> {
    let Value::Object(expected) = expected else {
        return None;
    };
    let Some(Value::Array(names)) = expected.get("sources") else {
        return None;
    };
    names
        .iter()
        .map(|name| match name {
            Value::String(name) if !name.code_points().any(|code| code == 0) => Some(name),
            _ => None,
        })
        .collect()
}

/// `check_declaration` checks, in order: the declaration is an object; `verus` is an object whose
/// [`PINS`] are strings; `command` is an array of strings that holds `--no-cheating`; its first
/// argument is `verus`; each argument, in order, holds no NUL and no line break and then encodes as
/// UTF-8; each argument behind the first that starts with `-` is one of [`OPTIONS`], a flag spelled
/// with no `=` or a value option with its value behind `=` or in the next argument, which is present
/// and starts with no `-`; the remaining arguments are `src/lib.rs` alone; `tests` is an object;
/// [`source_names`] reads `sources`; and `verified` is an integer of 1 or more. `check_declaration`
/// returns the arguments of `command`. The tool prints one argument per line, so an argument with no
/// NUL and no line break reads back from its line as itself. `check_declaration` compares the first
/// argument with the bare name `verus`, and the caller that runs the command finds that name on its
/// own `PATH`.
///
/// # Errors
///
/// `check_declaration` returns a tool failure whose reason states the first rule `expected` breaks.
pub fn check_declaration(expected: &Value) -> Result<Vec<&str>, Refusal> {
    let Value::Object(object) = expected else {
        return refuse("the declaration must be a JSON object".to_owned());
    };
    let pinned = match object.get("verus") {
        Some(Value::Object(pins)) => PINS
            .iter()
            .all(|key| matches!(pins.get(key), Some(Value::String(_)))),
        _ => false,
    };
    if !pinned {
        return refuse(format!(
            "the declared Verus pins must give {} as strings",
            PINS.join(", ")
        ));
    }
    let argv = match object.get("command") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(arg) => Some(arg),
                _ => None,
            })
            .collect::<Option<Vec<&Text>>>(),
        _ => None,
    };
    let Some(argv) = argv.filter(|argv| argv.iter().any(|arg| **arg == "--no-cheating")) else {
        return refuse(
            "the declared Verus command requires an argument list including --no-cheating"
                .to_owned(),
        );
    };
    if *argv[0] != "verus" {
        return refuse(format!(
            "the declared Verus command runs {}, not verus",
            argv[0].repr()
        ));
    }
    let spelled = check_arguments(&argv)?;
    if !matches!(object.get("tests"), Some(Value::Object(_))) {
        return refuse("the declared tests must map item names to claims".to_owned());
    }
    if source_names(expected).is_none() {
        return refuse("the declared sources must be a list of paths".to_owned());
    }
    if !matches!(object.get("verified"), Some(Value::Integer(count)) if *count >= Integer::from(1_u64))
    {
        return refuse("the declared verified count must be a positive integer".to_owned());
    }
    Ok(spelled)
}

fn check_arguments<'v>(argv: &[&'v Text]) -> Result<Vec<&'v str>, Refusal> {
    let mut spelled = Vec::with_capacity(argv.len());
    for arg in argv {
        if arg
            .code_points()
            .any(|code| code == 0 || is_line_break(code))
        {
            return refuse(format!(
                "the declared Verus argument {} holds a NUL or a line break",
                arg.repr()
            ));
        }
        let Some(arg) = arg.to_str() else {
            return refuse(format!(
                "the declared Verus argument {} is not valid UTF-8",
                arg.repr()
            ));
        };
        spelled.push(arg);
    }
    let mut operands = Vec::new();
    let mut rest = spelled.iter().skip(1);
    while let Some(&arg) = rest.next() {
        if !arg.starts_with('-') {
            operands.push(arg);
            continue;
        }
        let (name, attached) = arg
            .split_once('=')
            .map_or((arg, false), |(name, _)| (name, true));
        let takes = OPTIONS
            .iter()
            .find(|(option, _)| *option == name)
            .map(|&(_, takes)| takes)
            .filter(|&takes| takes || !attached);
        let Some(takes) = takes else {
            return refuse(format!(
                "the declared Verus command passes {}, which is not a listed option",
                Text::from(arg).repr()
            ));
        };
        if takes && !attached {
            let Some(&value) = rest.next() else {
                return refuse(format!("the declared Verus option {arg} has no value"));
            };
            if value.starts_with('-') {
                return refuse(format!(
                    "the declared Verus option {arg} takes {} as its value",
                    Text::from(value).repr()
                ));
            }
        }
    }
    if operands != [ROOT] {
        return refuse(format!(
            "the declared Verus command must compile the package root {ROOT} as its one source"
        ));
    }
    Ok(spelled)
}

fn refuse<T>(reason: String) -> Result<T, Refusal> {
    Err(Refusal::new(Code::ToolFailure, reason))
}
