//! A mutation's kill basis relates its edit to the original specification and actions.
//! The caller trusts the source directory and the paths named by the case.
//! Definition spans use code-point offsets even when a comment holds multibyte text.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::configuration::read_under;
use super::{
    Case, Definitions, Error, configuration, definitions, killing, names, reached, statements,
    uncommented, unquoted,
};
use crate::classes::{SPACE, compiled};
use crate::json::{Object, Value};
use crate::python::{self, WORD, is_word};
use crate::text::{self, Text};

static BINDING: LazyLock<Regex> = LazyLock::new(|| {
    let word = &*WORD;
    compiled(&format!(
        r"([A-Za-z_]{word}*){SPACE}*(?:\([^()]*\){SPACE}*)?(<-|=){SPACE}*(?:\[{SPACE}*{word}+{SPACE}*\]{SPACE}*)?({word}*)"
    ))
});

/// Use spans from `module` to retain its comment-blanked text outside definitions. Spans
/// from another version select the same code-point ranges, clipped to the available text.
pub fn module_lines(module: &str, found: &Definitions) -> String {
    let text = uncommented(module);
    let mut chars = text.chars();
    let mut kept = String::new();
    let mut at = 0;
    for def in found.ordered() {
        kept.extend(chars.by_ref().take(def.start - at));
        chars.nth(def.end - def.start - 1);
        at = def.end;
    }
    kept.extend(chars);
    kept
}

/// `text` supplies the definitions; `module` labels the original or edited text in a refusal.
pub fn read_definitions(case: &Case, module: &str, text: &str) -> Result<Definitions, Error> {
    definitions(text).map_err(|error| match error {
        Error::Refused(sentence) => {
            Error::Refused(format!("{}: {module}: {sentence}", case.name).into())
        }
        other => other,
    })
}

fn instantiates(text: &str) -> bool {
    if !text.contains("INSTANCE") {
        return false;
    }
    let plain = unquoted(&uncommented(text));
    plain.match_indices("INSTANCE").any(|(at, token)| {
        !plain[..at].chars().next_back().is_some_and(is_word)
            && !plain[at + token.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
    })
}

fn replacement_without_instances(module: &str, anchor: &str, replacement: &str) -> Option<String> {
    if instantiates(module) {
        return None;
    }
    let mutated = module.replace(anchor, replacement);
    (!instantiates(&mutated)).then_some(mutated)
}

fn strings<'a>(names: impl IntoIterator<Item = &'a str>) -> Value {
    Value::Array(
        names
            .into_iter()
            .map(|name| Value::String(name.into()))
            .collect(),
    )
}

/// `definition` names the edited target definition. `references` lists the names the killing
/// property reaches. `actions` lists the target definitions named by `Next`, except `Next` and
/// `Spec`, that reach the edit. Both lists use lexical order. An empty action list is a valid basis.
/// Reachability uses the original bodies: the target overrides the root, and configuration
/// substitutions override both. The caller validates the case before using its basis to judge a run.
///
/// # Errors
///
/// A missing target, base configuration or root yields [`Error::Os`] with the path of the read.
/// Reading the target precedes [`Error::Type`] for a missing mutation. A configuration pattern
/// error passes through as [`Error::Pattern`]. [`Error::Refused`] carries the first failed input,
/// specification, binding or edit check, including an edit reachable from `Init`.
pub fn kill_basis(case: &Case, source: &Path) -> Result<Object, Error> {
    let target = &case.target;
    let refuse = |reason: String| Error::Refused(format!("{}: {reason}", case.name).into());
    let property = killing(case)?;
    let module = read_under(source, target)?;
    let (anchor, replacement) = case
        .mutation
        .as_ref()
        .ok_or_else(|| Error::Type(Text::from("the case has no mutation")))?;
    let found = read_definitions(case, target, &module)?;
    let required = |name: Option<&str>| {
        name.and_then(|n| found.get(n)).ok_or_else(|| {
            refuse(format!(
                "{target} does not define {}",
                name.unwrap_or("None")
            ))
        })
    };
    let property = required(property.as_deref())?;
    let next = required(Some("Next"))?;
    if case.spec != "Spec"
        || !found.get("Spec").is_some_and(|spec| {
            text::words(&spec.body).collect::<String>() == r"Init/\[][Next]_vars"
        })
    {
        return Err(refuse(format!(
            r"the specification {} is not Init /\ [][Next]_vars of {target}",
            case.spec
        )));
    }
    let mutated = replacement_without_instances(&module, anchor, replacement).ok_or_else(|| {
        refuse(format!(
            "{target} instantiates a module, whose substitutions the kill rules do not follow"
        ))
    })?;
    let config = statements(&configuration(case, source)?)?;
    let assigned = config
        .iter()
        .filter(|(key, _)| matches!(key.as_str(), "CONSTANT" | "CONSTANTS"))
        .flat_map(|(_, operands)| operands)
        .map(|word| {
            if word.starts_with('"') {
                "\"\""
            } else {
                word.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let bindings: Vec<_> = BINDING
        .captures_iter(&assigned)
        .map(|m| m.extract::<3>().1)
        .collect();
    let overridden: BTreeSet<_> = bindings
        .iter()
        .map(|b| b[0])
        .filter(|name| found.get(name).is_some())
        .collect();
    if !overridden.is_empty() {
        return Err(refuse(format!(
            "the configuration overrides {}, which {target} defines",
            python::repr(&strings(overridden))
        )));
    }
    let root = format!("{}.tla", case.module);
    let root_defs = if root == *target {
        Definitions::default()
    } else {
        read_definitions(case, &root, &read_under(source, &root)?)?
    };
    let mut graph = root_defs.bodies();
    graph.extend(found.bodies());
    graph.extend(
        bindings
            .into_iter()
            .filter_map(|[name, arrow, value]| (arrow == "<-").then_some((name, value))),
    );

    let count = module.matches(anchor).count();
    if count != 1 {
        return Err(refuse(format!(
            "the mutation anchor occurs {count} times in {target}"
        )));
    }
    let byte = module.find(anchor).expect("the anchor occurs once");
    let start = module[..byte].chars().count();
    let end = start + anchor.chars().count();
    let hit: Vec<_> = found
        .ordered()
        .iter()
        .filter(|d| d.start < end && start < d.end)
        .collect();
    let [def] = hit.as_slice() else {
        let spanned = strings(hit.iter().map(|d| d.name.as_str()));
        return Err(refuse(format!(
            "the mutation anchor spans the definitions {} of {target}",
            python::repr(&spanned)
        )));
    };
    let name = def.name.as_str();
    if def.start > start || end > def.end {
        return Err(refuse(format!(
            "the mutation anchor reaches module text of {target} outside {name}"
        )));
    }
    let edited = read_definitions(case, &format!("the mutated {target}"), &mutated)?;
    if edited.ordered().len() != found.ordered().len()
        || found.ordered().iter().any(|old| {
            edited
                .get(&old.name)
                .is_none_or(|new| old.name != name && new.body != old.body)
        })
    {
        return Err(refuse(format!(
            "the mutation changes definitions of {target} other than {name}"
        )));
    }
    if module_lines(&mutated, &edited) != module_lines(&module, &found) {
        return Err(refuse(format!(
            "the mutation changes module text of {target} outside its definitions"
        )));
    }
    if reached(&graph, "Init").contains(name) {
        return Err(refuse(format!(
            "the mutation edits {name}, which Init reaches"
        )));
    }
    let named: BTreeSet<_> = names(&next.body)
        .filter(|n| !matches!(*n, "Next" | "Spec") && found.get(n).is_some())
        .collect();
    let actions = named
        .into_iter()
        .filter(|n| reached(&graph, n).contains(name));
    let mut result = Object::new();
    result.insert("definition", Value::String(name.into()));
    result.insert("references", strings(reached(&graph, &property.name)));
    result.insert("actions", strings(actions));
    Ok(result)
}

#[cfg(test)]
#[path = "kill_tests.rs"]
mod tests;
