//! The rules on the digests of cited texts. An action of an enrolled model and a credited theorem of Verus each have an
//! entry with a digest of the text and one of the words that cite it ([`crate::tla_check::reading`]). [`theorems`]
//! holds each theorem's entry to its statement as the sources have it, in every admission, and so in every credit.
//! [`judgment`] is the rule of `admit --base`: where the text's digest is another than the base's, the entry names the
//! reading of that change, whose `was` is the digest at the base, and where the words alone moved it keeps no reading of
//! the base's words. An entry that the base lacks, or that held no digest there, owes none.

use std::path::Path;

use super::checker::judge_fault;
use super::fault::Fault;
use super::pointer_ledgers::refused;
use super::pointer_sides::Tree;
use super::report::Refusal;
use crate::environ::Environ;
use crate::json::{Object, Value};
use crate::tla_check::reading;
use crate::verus::theorems::gaps;

const UNREAD: &str = "reading-missing";
const MOVED: &str = "theorem-digest";

/// The digest of each enrolled action's definition, by model and then by action.
const DEFINITIONS: &str = "verification/models/definitions.json";
/// The Verus trust inventory, whose `theorems` each record the digest of a theorem's statement.
const THEOREMS: &str = "verification/verus/inventory.json";

/// `judgment` compares the working tree's two registries with those of `base`.
///
/// # Errors
///
/// `judgment` returns the fault of a registry that the system or Git does not give.
pub(super) fn judgment(top: &Path, environ: &Environ, base: &str) -> Result<Vec<Refusal>, Fault> {
    let tree = Tree::new(top, environ);
    let mut refusals = Vec::new();
    for path in [DEFINITIONS, THEOREMS] {
        let (Some(new), Some(old)) = (tree.side.json(path)?, tree.at(base).json(path)?) else {
            continue;
        };
        let old = entries(path, &old);
        for (name, new) in entries(path, &new) {
            let held = old.iter().find(|(known, _)| *known == name);
            if let Some(reason) = held.and_then(|(_, old)| reading::unread(old, new)) {
                refusals.push(refused(UNREAD, path, &format!("{name}: {reason}")));
            }
        }
    }
    Ok(refusals)
}

/// A refusal for each theorem of the Verus declaration whose statement, or whose sentence there, is another than the one
/// whose digest the trust inventory records, where `catalog` holds a record of the job `verus`. The lane's own judge
/// passes such a statement, since it holds the verifier's run to the sources as they stand.
///
/// # Errors
///
/// `theorems` returns the fault of a declaration, an inventory or a source that is not read.
pub(super) fn theorems(top: &Path, catalog: &Value) -> Result<Vec<Refusal>, Fault> {
    let verus = |record: &Value| match record {
        Value::Object(record) => record.get("job") == Some(&Value::String("verus".into())),
        _ => false,
    };
    let Value::Object(catalog) = catalog else {
        return Ok(Vec::new());
    };
    match catalog.get("records") {
        Some(Value::Array(records)) if records.iter().any(verus) => {
            let gaps = gaps(top).map_err(judge_fault)?;
            let refusal = |gap: &String| refused(MOVED, THEOREMS, gap);
            Ok(gaps.iter().map(refusal).collect())
        }
        _ => Ok(Vec::new()),
    }
}

/// The entries of the registry at `path`, each with its name as a refusal shows it: those of each model, or those of
/// the inventory's theorems.
fn entries<'v>(path: &str, registry: &'v Value) -> Vec<(String, &'v Object)> {
    let Value::Object(registry) = registry else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (group, held) in registry.iter() {
        if let Value::Object(held) = held
            && (path != THEOREMS || *group == "theorems")
        {
            for (name, entry) in held.iter() {
                if let Value::Object(entry) = entry {
                    found.push((format!("{group} {name}"), entry));
                }
            }
        }
    }
    found
}

#[cfg(test)]
#[path = "readings_tests.rs"]
mod tests;
