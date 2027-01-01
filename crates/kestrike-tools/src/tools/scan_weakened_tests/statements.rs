//! What the Rust texts of the proof lanes assert, at the merge base and at the head.
//!
//! The lanes `kani`, `genmc` and `loom` hold a harness, a kernel and a model case by its name and its
//! outcome, and one that keeps its name and asserts less passes them. So a function of such a text may not
//! assert less than it did. A function's count is its own assertions that can fail, and each mention of a
//! function of the same proof that asserts, so a dropped call of a checking helper counts as well.
//!
//! The count says how many assertions stand and not what they state: a weaker condition in a standing
//! assertion, a narrower assumption and a smaller input keep it.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::json::{self, Integer, Value};
use crate::rust_text::{Lexeme, blank, code, lexemes};
use crate::text::words;

use super::declarations::{Function, functions};
use super::{Change, Class, Failure, Finding, Shown};

/// Every file under this directory is a text of the GenMC lane.
const GENMC: &str = "verification/genmc/packages/";

/// The declaration of the lane `kani`, which holds each harness to a count of checks.
pub const KANI: &str = "verification/kani/expected.json";

static ASSERTION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\b((?:debug_)?assert{WORD}*|check|panic|unreachable){SPACE}*!{SPACE}*([(\[{{])"
    ))
});

static NAME: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("{WORD}+")));

/// A changed Rust file: its path, its text at the merge base and its text at the head, empty where the
/// commit lacks the file.
pub type Changed<'t> = (&'t str, &'t str, &'t str);

/// `emptied` reports each function of a proof lane's text that asserts less at the head than at the base.
/// A function that left its file is no finding where a changed file gains a function of that name, in any
/// module, that asserts as much. One such arrival stands for one departure.
pub fn emptied(files: &[Changed<'_>]) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut arrived: Option<HashMap<String, Vec<usize>>> = None;
    for &(path, old, new) in files {
        let mut before = asserted(path, old);
        before.retain(|stated| stated.proof && stated.count > 0);
        if before.is_empty() {
            continue;
        }
        let after: HashMap<String, usize> = asserted(path, new)
            .into_iter()
            .map(|stated| (stated.name, stated.count))
            .collect();
        for Stated { name, count, .. } in before {
            let now = after.get(&name).copied();
            let stands = now.map_or_else(
                || {
                    let arrived = arrived.get_or_insert_with(|| arrivals(files));
                    let counts = arrived.get_mut(last(&name));
                    counts.is_some_and(|counts| took(counts, count))
                },
                |now| now >= count,
            );
            if !stands {
                found.push(Finding {
                    path: path.to_owned(),
                    change: fell(format!("{name} assertions"), count, now),
                });
            }
        }
    }
    found
}

/// `fell` is the change of `name` from `old` to `new`, `None` for a name that the head lacks.
pub fn fell(name: String, old: usize, new: Option<usize>) -> Change {
    let shown = |count| Shown::Count(Integer::from(count as u64));
    Change::new(
        Class::StatementEmptied,
        name,
        shown(old),
        new.map_or_else(Shown::absent, shown),
    )
}

/// `arrivals` gives, by last name, the counts of the functions that the head's text of a changed file
/// declares and its base's text does not.
fn arrivals(files: &[Changed<'_>]) -> HashMap<String, Vec<usize>> {
    let mut found: HashMap<String, Vec<usize>> = HashMap::new();
    for &(path, old, new) in files {
        let held: HashSet<String> = functions(old).into_iter().map(|f| f.name).collect();
        for Stated { name, count, .. } in asserted(path, new) {
            if !held.contains(&name) {
                found.entry(last(&name).to_owned()).or_default().push(count);
            }
        }
    }
    found
}

/// `took` takes the least of `counts` that is `least` or more, and is false where there is none.
fn took(counts: &mut Vec<usize>, least: usize) -> bool {
    let fits = (0..counts.len()).filter(|&at| counts[at] >= least);
    fits.min_by_key(|&at| counts[at])
        .map(|at| counts.swap_remove(at))
        .is_some()
}

/// `fewer` reports each harness whose count of checks falls from the Kani declaration `old` to `new`, each
/// text empty at a commit that lacks it. An `old` that is no JSON is one finding, since no fall from it can
/// be read.
///
/// # Errors
///
/// `fewer` refuses a `new` that is no JSON.
pub fn fewer(old: &str, new: &str) -> Result<Vec<Change>, Failure> {
    let new = declared_checks(new)?;
    let Ok(old) = declared_checks(old) else {
        let [old, new] = ["unreadable".to_owned(), format!("{} counts", new.len())];
        return Ok(vec![Change::new(
            Class::StatementEmptied,
            "checks".to_owned(),
            Shown::Word(old),
            Shown::Word(new),
        )]);
    };
    let falls = old.into_iter().filter_map(|(name, old)| {
        let new = new.iter().find(|(kept, _)| *kept == name)?.1;
        (new < old).then(|| fell(format!("{name} checks"), old, Some(new)))
    });
    Ok(falls.collect())
}

fn declared_checks(text: &str) -> Result<Vec<(String, usize)>, Failure> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let declared =
        json::parse(text).map_err(|error| Failure::Refused(format!("{KANI}: {error}")))?;
    let Value::Object(declared) = declared else {
        return Ok(Vec::new());
    };
    let Some(Value::Object(checks)) = declared.get("checks") else {
        return Ok(Vec::new());
    };
    let count = |value: &Value| match value {
        Value::Integer(count) => count.to_string().parse().ok(),
        _ => None,
    };
    let counts = checks.iter();
    Ok(counts
        .filter_map(|(name, value)| Some((name.to_string(), count(value)?)))
        .collect())
}

/// The functions of one name in a text. `proof` holds where a proof lane runs one of them, and `count` sums
/// what they assert.
struct Stated {
    name: String,
    proof: bool,
    count: usize,
}

/// `asserted` counts what each name of `text`, the text of `path`, asserts, in file order. Text inside a
/// nested function counts for that function alone.
fn asserted(path: &str, text: &str) -> Vec<Stated> {
    let (view, declared) = (code(text), functions(text));
    let written = uncommented(text);
    let proofs = proofs(path, &declared);
    let owner = |at: usize| {
        declared
            .iter()
            .rposition(|function| function.body.contains(&at))
    };
    let mut own = vec![0; declared.len()];
    for found in ASSERTION.captures_iter(&view) {
        let (name, open) = (&found[1], found.get(2).expect("the pattern opens").start());
        if let Some(owner) = owner(open)
            && !vacuous(name, &arguments(&written, &view, open))
        {
            own[owner] += 1;
        }
    }
    let mentions: Vec<(usize, &str)> = NAME
        .find_iter(&view)
        .filter(|name| !names_fn(&view[..name.start()]))
        .filter_map(|name| Some((owner(name.start())?, name.as_str())))
        .collect();
    let mut counts = own.clone();
    loop {
        let asserting: HashSet<&str> = (declared.iter().zip(&proofs).zip(&counts))
            .filter(|((_, proof), count)| **proof && **count > 0)
            .map(|((function, _), _)| last(&function.name))
            .collect();
        let mut next = own.clone();
        for &(owner, name) in &mentions {
            next[owner] += usize::from(asserting.contains(name));
        }
        if next == counts {
            break;
        }
        counts = next;
    }
    let mut found: Vec<Stated> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for ((function, proof), count) in declared.into_iter().zip(proofs).zip(counts) {
        let at = *index.entry(function.name.clone()).or_insert(found.len());
        if at == found.len() {
            found.push(Stated {
                name: function.name,
                proof: false,
                count: 0,
            });
        }
        found[at].proof |= proof;
        found[at].count += count;
    }
    found
}

/// `proofs` says of each function of `path` whether a proof lane runs it: all of a GenMC package's file, and
/// those in a module that holds a Kani harness or a function that starts a Loom model, with its inner
/// modules. The module of such a function is the inline module around it, also where the function stands in
/// a macro's template or another block of that module.
fn proofs(path: &str, declared: &[Function]) -> Vec<bool> {
    let proving: HashSet<&str> = declared
        .iter()
        .filter(|function| function.proves)
        .map(|function| {
            let mut held = module(&function.name);
            while last(held) == "{}" {
                held = module(held);
            }
            held
        })
        .collect();
    let held = |name: &str| {
        proving.iter().any(|&proving| {
            proving.is_empty()
                || module(name)
                    .strip_prefix(proving)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        })
    };
    declared
        .iter()
        .map(|function| path.starts_with(GENMC) || held(&function.name))
        .collect()
}

/// `names_fn` holds where the word behind `ahead` is the name that a `fn` declares, which calls nothing.
fn names_fn(ahead: &str) -> bool {
    let ahead = ahead.strip_suffix("r#").unwrap_or(ahead).trim_end();
    ahead
        .strip_suffix("fn")
        .is_some_and(|ahead| !ahead.ends_with(is_word))
}

fn module(name: &str) -> &str {
    name.rsplit_once("::").map_or("", |(module, _)| module)
}

pub fn last(name: &str) -> &str {
    name.rsplit_once("::").map_or(name, |(_, last)| last)
}

/// `uncommented` is `text` with its comments blanked and its literals kept, each other byte at its offset.
fn uncommented(text: &str) -> String {
    let mut written = text.to_owned();
    for (kind, start, end) in lexemes(text) {
        if matches!(kind, Lexeme::Comment | Lexeme::Unclosed) {
            written.replace_range(start..end, &blank(&text[start..end]));
        }
    }
    written
}

/// `arguments` reads the arguments of the macro whose bracket opens at `open`, each without its white space.
fn arguments(text: &str, view: &str, open: usize) -> Vec<String> {
    let mut found = Vec::new();
    let (mut depth, mut start) = (0_usize, open + 1);
    for (at, byte) in view.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 1 => {}
            _ => continue,
        }
        if depth == 0 || byte == b',' {
            found.push(words(&text[start..at]).collect());
            start = at + 1;
        }
        if depth == 0 {
            break;
        }
    }
    found
}

/// `vacuous` holds for an assertion that no run can fail by its text alone: of `true`, or of a text that it
/// compares with the same text.
fn vacuous(name: &str, arguments: &[String]) -> bool {
    let first = arguments.first().map_or("", String::as_str);
    if name.ends_with("_eq") {
        return arguments.get(1).is_some_and(|second| second == first);
    }
    let holds = matches!(name, "assert" | "debug_assert" | "check");
    holds && (first == "true" || first.split_once("==").is_some_and(|(l, r)| l == r))
}

#[cfg(test)]
#[path = "statements_tests.rs"]
mod tests;
