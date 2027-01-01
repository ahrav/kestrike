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

use crate::classes::{SPACE, WORD, compiled};
use crate::json::Integer;
use crate::rust_text::code;
use crate::text::words;

use super::declarations::{Function, functions};
use super::{Change, Class, Finding, Shown};

/// Every file under this directory is a text of the GenMC lane.
const GENMC: &str = "verification/genmc/packages/";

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
/// module, that asserts as much.
pub fn emptied(files: &[Changed<'_>]) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut arrived: Option<HashMap<String, usize>> = None;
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
            let kept = now.or_else(|| {
                let arrived = arrived.get_or_insert_with(|| arrivals(files));
                arrived.get(last(&name)).copied()
            });
            if kept.is_none_or(|kept| kept < count) {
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

/// `arrivals` gives, by last name, the largest count among the functions that the head's text of a changed
/// file declares and its base's text does not.
fn arrivals(files: &[Changed<'_>]) -> HashMap<String, usize> {
    let mut found = HashMap::new();
    for &(path, old, new) in files {
        let held: HashSet<String> = functions(old).into_iter().map(|f| f.name).collect();
        for Stated { name, count, .. } in asserted(path, new) {
            if !held.contains(&name) {
                let most = found.entry(last(&name).to_owned()).or_insert(0);
                *most = count.max(*most);
            }
        }
    }
    found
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
            && !vacuous(name, &arguments(text, &view, open))
        {
            own[owner] += 1;
        }
    }
    let mentions: Vec<(usize, &str)> = NAME
        .find_iter(&view)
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

fn module(name: &str) -> &str {
    name.rsplit_once("::").map_or("", |(module, _)| module)
}

pub fn last(name: &str) -> &str {
    name.rsplit_once("::").map_or(name, |(_, last)| last)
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
