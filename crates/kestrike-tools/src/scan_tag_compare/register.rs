//! An AArch64 register number is part of its name; only a lane index or an arrangement count takes a numeric value.

use super::{A64_WIDTH, Class, End, X86_ALIASES};
use crate::classes::compiled;
use crate::python::{DIGIT, decimal};
use crate::text::{Text, strip_str};
use regex::Regex;
use std::sync::LazyLock;

fn pattern(form: &str) -> Regex {
    compiled(&format!(r"\A(?:{})\z", form.replace(r"\d", &DIGIT)))
}

pub static A64_LANE: LazyLock<Regex> = LazyLock::new(|| pattern(r"v\d+\.([bhsd])\[(\d+)\]"));
static ELEMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"v\d+\.\d*([bhsd])|([bhsd])\d+"));
static REGISTER: LazyLock<Regex> = LazyLock::new(|| pattern(r"([xwqdshbv])(\d+)"));
static SHAPE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(\d+)([bhsd])"));

fn width(kind: &str) -> i128 {
    A64_WIDTH
        .iter()
        .find(|(name, _)| *name == kind)
        .expect("the matched register kind has a width")
        .1
}

fn byte_count(digits: &str, size: i128) -> Result<i128, End> {
    let count = decimal(digits).map_err(|statement| End::Raised {
        class: Class::ValueError,
        statement,
    })?;
    count
        .to_string()
        .parse::<i128>()
        .ok()
        .and_then(|n| n.checked_mul(size))
        .ok_or_else(End::range)
}

/// The default element occupies one byte, including for an unrecognized operand.
pub fn element(operand: &Text) -> i128 {
    operand
        .to_str()
        .and_then(|s| {
            ELEMENT
                .captures(&strip_str(s).to_ascii_lowercase())
                .map(|c| {
                    width(
                        c.get(1)
                            .or(c.get(2))
                            .expect("one element alternative matched")
                            .as_str(),
                    )
                })
        })
        .unwrap_or(1)
}

/// Lane offsets are byte offsets from the start of the register.
pub fn lane(operand: &Text) -> Result<Option<(i128, i128)>, End> {
    let Some(text) = operand.to_str() else {
        return Ok(None);
    };
    let text = strip_str(text).to_ascii_lowercase();
    let Some(c) = A64_LANE.captures(&text) else {
        return Ok(None);
    };
    let size = width(&c[1]);
    Ok(Some((byte_count(&c[2], size)?, size)))
}

/// The arrangement after the first dot sets the width only for a vector register with a count and an element kind.
pub fn register(arch: &str, operand: &Text) -> Result<Option<(String, i128)>, End> {
    let operand = operand.strip();
    if arch == "x86-64" {
        return Ok(operand
            .to_str()
            .and_then(|s| X86_ALIASES.get(&s.to_ascii_lowercase()))
            .cloned());
    }
    let (name, arrangement) = operand.partition(b'.');
    let Some(name) = name.to_str() else {
        return Ok(None);
    };
    let name = name.to_ascii_lowercase();
    let special = match &*name {
        "sp" | "wsp" => Some(("sp", 8)),
        "xzr" => Some(("zero", 8)),
        "wzr" => Some(("zero", 4)),
        "fp" => Some(("x29", 8)),
        "lr" => Some(("x30", 8)),
        _ => None,
    };
    if let Some((name, width)) = special {
        return Ok(Some((name.into(), width)));
    }
    let Some(c) = REGISTER.captures(&name) else {
        return Ok(None);
    };
    let kind = &c[1];
    let prefix = if matches!(kind, "x" | "w") { "x" } else { "v" };
    let mut size = width(kind);
    if kind == "v"
        && let Some(arrangement) = arrangement.to_str()
        && let Some(shape) = SHAPE.captures(&arrangement.to_ascii_lowercase())
    {
        size = byte_count(&shape[1], width(&shape[2]))?;
    }
    Ok(Some((format!("{prefix}{}", &c[2]), size)))
}
