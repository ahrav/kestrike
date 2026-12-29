use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io;
use std::ops::Range;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes;
use crate::paths;
use crate::python;
use crate::quint_check::case::property_repr;
use crate::quint_check::dispatch::{no_room, read_opened};
use crate::quint_check::forms::mutated;
use crate::quint_check::{Case, Command, FIXTURE_LIMIT, Refusal};
use crate::text::strip_str;

#[cfg(test)]
#[path = "reduce_tests.rs"]
mod tests;

static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\A  (pure val|pure def|action|def|val|type|var|const) ({}+)",
        *python::WORD
    ))
});
static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(
        r"\b(?:pure[ \t]+(?:val|def)|action|def|val|type|var|const|run|temporal|assume|import|export)\b",
    )
});

const PRUNABLE: [&str; 4] = ["action", "def", "val", "pure def"];

/// [`items`] splits a model of at most `LINES` lines, so its line table holds at most `LINES` slices.
const LINES: usize = 1 << 18;

#[derive(Debug)]
pub(in crate::quint_check) struct Item<'t> {
    pub(in crate::quint_check) kind: &'t str,
    pub(in crate::quint_check) name: &'t str,
    pub(in crate::quint_check) lines: Vec<&'t str>,
}

#[derive(Debug)]
pub(in crate::quint_check) struct Items<'t> {
    pub(in crate::quint_check) head: Vec<&'t str>,
    pub(in crate::quint_check) found: Vec<Item<'t>>,
    pub(in crate::quint_check) tail: Vec<&'t str>,
}

fn refused(case: &str, reason: &str, line: &str) -> Refusal {
    Refusal(format!(
        "{case}: the model holds {reason}: {}",
        property_repr(line)
    ))
}

/// `words` yields each longest run of [`python::is_word`] characters that opens with an ASCII letter or `_`,
/// the first such opening behind the run before it.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let opens = |byte: u8| byte.is_ascii_alphabetic() || byte == b'_';
        let word = &rest[rest.bytes().position(opens)?..];
        let end = word.find(|c| !python::is_word(c)).unwrap_or(word.len());
        let (word, behind) = word.split_at(end);
        rest = behind;
        Some(word)
    })
}

/// `quoted` finds the first string or comment of `text` that opens at `from` or behind it: a string through its
/// closing quote, a line comment up to its line break, a block comment through its first `*/`. A string or a
/// block comment that has no end gives its opening alone, `"` or `/*`.
fn quoted(text: &str, from: usize) -> Option<Range<usize>> {
    let mut start = from;
    loop {
        let opens = |byte: u8| matches!(byte, b'"' | b'/');
        start += text[start..].bytes().position(opens)?;
        let span = &text[start..];
        let len = if span.starts_with('"') {
            span[1..].find('"').map_or(1, |end| end + 2)
        } else if span.starts_with("//") {
            span.find('\n').unwrap_or(span.len())
        } else if span.starts_with("/*") {
            span[2..].find("*/").map_or(2, |end| end + 4)
        } else {
            start += 1;
            continue;
        };
        return Some(start..start + len);
    }
}

/// `entries` supplies the roots for reachability. It roots `init` unless `case.fields().extra` holds the marker
/// `own_init` gives.
pub(in crate::quint_check) fn entries(case: &Case, own_init: Option<&str>) -> BTreeSet<String> {
    let f = case.fields();
    let named = [f.invariant.as_deref(), f.step.as_deref()];
    let mut names: BTreeSet<String> = std::iter::once(f.extra.as_str())
        .chain(f.recipe.iter().map(String::as_str))
        .chain(named.into_iter().flatten())
        .flat_map(words)
        .map(Into::into)
        .collect();
    if !own_init.is_some_and(|marker| f.extra.contains(marker)) {
        names.insert("init".into());
    }
    if f.recipe.is_empty() && f.step.as_deref().unwrap_or_default().is_empty() {
        names.insert("step".into());
    }
    names
}

/// `bare` blanks strings and comments while preserving byte offsets and line breaks. It refuses an
/// unterminated span or a nonblank continuation line that starts with fewer than three spaces.
fn bare(text: &str, lines: &[&str], case: &str) -> Result<String, Refusal> {
    let mut out = String::new();
    if out.try_reserve_exact(text.len()).is_err() {
        no_room();
        return Err(Refusal(format!(
            "{case}: out of memory for the model's text"
        )));
    }
    let (mut end, mut counted, mut at) = (0, 0, 0);
    while let Some(found) = quoted(text, end) {
        let span = &text[found.clone()];
        let open = span == "\"" || span == "/*";
        if open || span.contains('\n') {
            at += text[counted..found.start].matches('\n').count();
            counted = found.start;
            if open {
                let reason = "a string or a block comment that has no end";
                return Err(refused(case, reason, lines[at]));
            }
            let mut continued = lines.iter().skip(at + 1).take(span.matches('\n').count());
            if let Some(line) =
                continued.find(|l| !strip_str(l).is_empty() && !l.starts_with("   "))
            {
                let reason = "a string or a block comment that continues onto a line not indented past two spaces";
                return Err(refused(case, reason, line));
            }
        }
        out.push_str(&text[end..found.start]);
        out.extend(
            span.bytes()
                .map(|byte| if byte == b'\n' { '\n' } else { ' ' }),
        );
        end = found.end;
    }
    out.push_str(&text[end..]);
    Ok(out)
}

/// `table` counts empty input as one line and a trailing `\n` as a final empty line.
///
/// # Errors
///
/// `table` returns `<case>: the model holds more than <LINES> lines` for a `text` of more than [`LINES`] lines,
/// before storing the first excess slice. It returns `<case>: out of memory for the model's lines`
/// if the line table cannot reserve space for another slice.
fn table<'t>(text: &'t str, case: &str) -> Result<Vec<&'t str>, Refusal> {
    let filled = || {
        let mut lines = Vec::new();
        for line in text.split('\n') {
            if lines.len() == LINES {
                return Err(true);
            }
            lines.try_reserve(1).map_err(|_| false)?;
            lines.push(line);
        }
        Ok(lines)
    };
    filled().map_err(|long| {
        if long {
            return Refusal(format!("{case}: the model holds more than {LINES} lines"));
        }
        no_room();
        Refusal(format!("{case}: out of memory for the model's lines"))
    })
}

pub(in crate::quint_check) fn items<'t>(text: &'t str, case: &str) -> Result<Items<'t>, Refusal> {
    let lines = table(text, case)?;
    let bared = bare(text, &lines, case)?;
    let missing = |what: &str| Refusal(format!("{case}: the model holds no line that {what}"));
    let last = lines
        .iter()
        .rposition(|line| *line == "}")
        .ok_or_else(|| missing("closes its module"))?;
    let first = 1 + lines
        .iter()
        .position(|line| line.starts_with("module "))
        .ok_or_else(|| missing("opens a module"))?;
    let (mut found, mut block) = (Vec::new(), Vec::new());
    let mut opened: Option<(&str, &str)> = None;
    let (mut closed, mut depth) = (false, 0usize);
    let (mut parens, mut brackets) = (0usize, 0usize);
    let paired = lines.iter().zip(bared.split('\n')).take(last).skip(first);
    for (&line, plain) in paired {
        let level = line.starts_with("  ") && !line.starts_with("   ");
        let doc = level && line.starts_with("  ///");
        let opening = (level && !doc)
            .then(|| ITEM.captures(line))
            .flatten()
            .map(|m| {
                let (_, [kind, name]) = m.extract();
                (kind, name)
            });
        let closing = line.starts_with("  }");
        if level && !doc && opening.is_none() && !closing {
            return Err(refused(
                case,
                "a module-level line that opens no item",
                line,
            ));
        }
        let body = if closing {
            depth > 0
        } else {
            line.starts_with("   ")
        };
        if !strip_str(line).is_empty()
            && !doc
            && opening.is_none()
            && !(opened.is_some() && body && !closed)
        {
            return Err(refused(case, "a line outside every item's body", line));
        }
        if (doc || opening.is_some())
            && let Some((kind, name)) = opened.take()
        {
            if depth > 0 {
                return Err(refused(case, "an item that ends with a brace open", name));
            }
            let lines = std::mem::take(&mut block);
            found.push(Item { kind, name, lines });
        }
        block.push(line);
        if opening.is_some() {
            opened = opening;
            closed = false;
        }
        // A blank line changes no count below, and a line that opens inside a brace and closes none holds no
        // declaration of the module's level.
        let plain = if plain.bytes().all(|byte| byte == b' ') {
            ""
        } else {
            plain
        };
        let level_reached = !plain.is_empty() && (depth == 0 || plain.contains('}'));
        let mut declarations = level_reached.then(|| DECLARATION.find_iter(plain).peekable());
        for (offset, byte) in plain.bytes().enumerate() {
            let starts_declaration = declarations
                .as_mut()
                .and_then(|found| found.next_if(|item| item.start() == offset))
                .is_some();
            if starts_declaration
                && depth == 0
                && parens == 0
                && brackets == 0
                && !(opening.is_some() && offset == 2)
            {
                let before = plain[..offset].trim();
                if !(before.is_empty() || before.ends_with('=') || before.ends_with("=>")) {
                    return Err(refused(
                        case,
                        "a second declaration on an item's line",
                        line,
                    ));
                }
            }
            match byte {
                b'{' => depth += 1,
                b'}' if depth == 0 => {
                    let reason = "a line that closes a brace its item does not hold open";
                    return Err(refused(case, reason, line));
                }
                b'}' => depth -= 1,
                b'(' => parens += 1,
                b')' => parens = parens.saturating_sub(1),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                _ => {}
            }
        }
        closed |= closing;
    }
    let Some((kind, name)) = opened else {
        return Err(Refusal(format!(
            "{case}: the model ends in a doc comment that no item follows"
        )));
    };
    if depth > 0 {
        return Err(refused(case, "an item that ends with a brace open", name));
    }
    found.push(Item {
        kind,
        name,
        lines: block,
    });
    Ok(Items {
        head: lines[..first].to_vec(),
        found,
        tail: lines[last..].to_vec(),
    })
}

pub(in crate::quint_check) fn code<'t>(block: &[&'t str]) -> HashSet<&'t str> {
    block
        .iter()
        .filter(|line| !line.starts_with("  ///"))
        .flat_map(|line| words(line))
        .collect()
}

/// `prune` returns a `Refusal` when two items of one namespace define the same name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::quint_check) enum Names {
    /// Every kind of item defines names in one namespace.
    Shared,
    /// Types define names in one namespace and the items of every other kind in a second one.
    TypesApart,
}

pub(in crate::quint_check) fn prune(
    text: &str,
    keep: &BTreeSet<String>,
    case: &str,
    names: Names,
) -> Result<String, Refusal> {
    let Items { head, found, tail } = items(text, case)?;
    let spaces: &[fn(&Item<'_>) -> bool] = match names {
        Names::Shared => &[|_| true],
        Names::TypesApart => &[|item| item.kind == "type", |item| item.kind != "type"],
    };
    for space in spaces {
        let mut counts = BTreeMap::new();
        for item in found.iter().filter(|item| space(item)) {
            *counts.entry(item.name).or_insert(0usize) += 1;
        }
        let repeated: Vec<_> = counts
            .into_iter()
            .filter(|&(_, count)| count > 1)
            .map(|(name, _)| property_repr(name))
            .collect();
        if !repeated.is_empty() {
            return Err(Refusal(format!(
                "{case}: the model defines [{}] more than once",
                repeated.join(", ")
            )));
        }
    }
    let prunable = |item: &Item<'_>| PRUNABLE.contains(&item.kind);
    let named: HashMap<&str, &[&str]> = found
        .iter()
        .filter(|item| prunable(item))
        .map(|item| (item.name, item.lines.as_slice()))
        .collect();
    let kept_kinds = found.iter().filter(|item| !prunable(item));
    let mut frontier: Vec<&str> = keep.iter().map(String::as_str).collect();
    frontier.extend(kept_kinds.flat_map(|item| code(&item.lines)));
    let mut reached = HashSet::new();
    while let Some(name) = frontier.pop() {
        if let Some(lines) = named.get(name)
            && reached.insert(name)
        {
            frontier.extend(code(lines));
        }
    }
    let kept = found
        .iter()
        .filter(|item| !prunable(item) || reached.contains(item.name))
        .flat_map(|item| item.lines.iter().copied());
    Ok(head
        .into_iter()
        .chain(kept)
        .chain(tail)
        .collect::<Vec<_>>()
        .join("\n"))
}

/// `model` reports a close error in preference to a read error when both occur.
pub(in crate::quint_check) fn model(source: &Path, file: &str) -> Result<String, Refusal> {
    let whole = paths::join(source.as_os_str().as_bytes(), file.as_bytes());
    let path = PathBuf::from(OsString::from_vec(paths::pure_bytes(&whole)));
    let failed = |e| Refusal(format!("{}: {e}", path.display()));
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&path)
        .map_err(failed)?;
    let regular = opened.metadata().and_then(|status| {
        if !status.is_file() {
            let kind = io::ErrorKind::InvalidInput;
            Err(io::Error::new(kind, "not a regular file"))
        } else if status.len() > FIXTURE_LIMIT {
            let large = format!("the file holds more than {FIXTURE_LIMIT} bytes");
            Err(io::Error::new(io::ErrorKind::FileTooLarge, large))
        } else {
            Ok(())
        }
    });
    match regular {
        Ok(()) => read_opened(opened, crate::fixtures::close).map_err(failed),
        Err(error) => {
            crate::fixtures::close(opened).map_err(failed)?;
            Err(failed(error))
        }
    }
}

/// `instance` returns the whole mutated text for `Command::Typecheck` and `Command::Replay`, and otherwise the
/// mutated text pruned to what the case reaches. For a pruned text it returns a `Refusal` where leaving one mutation
/// out gives the same pruned text or leaves a later mutation's target absent or repeated.
pub(in crate::quint_check) fn instance(
    case: &Case,
    original: &str,
    own_init: Option<&str>,
    names: Names,
) -> Result<String, Refusal> {
    let f = case.fields();
    let mut text = mutated(&f.name, original.to_owned(), &f.mutations)?;
    if matches!(f.command, Command::Typecheck | Command::Replay) {
        return Ok(text);
    }
    let keep = entries(case, own_init);
    text = prune(&text, &keep, &f.name, names)?;
    for at in 0..f.mutations.len() {
        let others = f.mutations.iter().take(at).chain(&f.mutations[at + 1..]);
        let others = mutated(&f.name, original.to_owned(), others).map_err(|_| {
            Refusal(format!(
                "{}: mutation {} cannot be left out: a later mutation needs it",
                f.name,
                at + 1
            ))
        })?;
        if prune(&others, &keep, &f.name, names)? == text {
            return Err(Refusal(format!(
                "{}: mutation {} changes no item of the case's instance",
                f.name,
                at + 1
            )));
        }
    }
    Ok(text)
}
