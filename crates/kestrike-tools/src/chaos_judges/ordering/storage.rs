//! Reach and ordering decisions reserve capacity before extending vectors or text.

use std::borrow::Cow;
use std::fmt;

use crate::chaos_judges::core::{Evidence, Verdict};
use crate::json::{Object, Value};
use crate::text::try_text;

pub(in crate::chaos_judges) fn slots<T>(length: usize) -> Result<Vec<T>, Verdict> {
    let mut items = Vec::new();
    items.try_reserve_exact(length)?;
    Ok(items)
}

pub(in crate::chaos_judges) fn push<T>(items: &mut Vec<T>, item: T) -> Result<(), Verdict> {
    items.try_reserve(1)?;
    items.push(item);
    Ok(())
}

pub(in crate::chaos_judges) fn formatted(args: fmt::Arguments<'_>) -> Result<String, Verdict> {
    Ok(crate::text::try_format(args)?)
}

pub(in crate::chaos_judges) fn joined(separator: &str, parts: &[&str]) -> Result<String, Verdict> {
    Ok(crate::text::try_join_str(separator, parts.iter().copied())?)
}

pub(in crate::chaos_judges) fn write(
    out: &mut String,
    args: fmt::Arguments<'_>,
) -> Result<(), Verdict> {
    let piece = formatted(args)?;
    out.try_reserve(piece.len())?;
    out.push_str(&piece);
    Ok(())
}

pub(in crate::chaos_judges) fn put(
    out: &mut Object,
    key: &str,
    value: Value,
) -> Result<(), Verdict> {
    Ok(out.try_insert(try_text!(key)?, value)?)
}

/// A run override owns its fields. A freshly decoded record moves into it; an outer
/// override remains in force after this one, so its caller receives a checked copy.
pub(in crate::chaos_judges) fn run_override(evidence: &Evidence) -> Result<Object, Verdict> {
    match evidence.full_run()? {
        Cow::Owned(run) => Ok(run),
        Cow::Borrowed(run) => Ok(run.try_clone()?),
    }
}
