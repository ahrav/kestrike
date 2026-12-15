use std::collections::BTreeSet;
use std::sync::LazyLock;

use kestrike_tools::genmc::transcription::transcription_drift;
use kestrike_tools::json::{self, Value};
use kestrike_tools::python::truthy;

use super::{
    Checkout, EXPECTED, ROOT, array, entries, entry, member, object, read_repo, string,
    transcription_files,
};

/// The document `mutants.json` holds one or more mutants for each binding entry, in the table's
/// order. A mutant names its class of drift, its file under the checkout and replacements of texts
/// that each occur once in that file.
static DOCUMENT: LazyLock<Value> =
    LazyLock::new(|| json::parse(include_str!("mutants.json")).expect("mutants.json is JSON"));

/// The text each class of drift puts into the drift line of its entry. For `lost`, `missing` and
/// `duplicated` the line holds the site's call directly ahead of the text.
pub(crate) const SYMPTOM: [(&str, &str); 7] = [
    ("lost", " appears 1 times in "),
    ("moved", "operation no longer comes"),
    ("missing", " appears 0 times in "),
    ("duplicated", " appears 2 times in "),
    ("masked", "operands are"),
    ("weakened", "orderings are"),
    ("unanchored", " appears 0 times in its scope"),
];

pub(crate) struct Mutant {
    pub(crate) kind: &'static str,
    pub(crate) file: &'static str,
    pub(crate) replacements: Vec<(&'static str, &'static str)>,
}

pub(crate) fn table() -> Vec<(&'static str, Vec<Mutant>)> {
    array(member(&DOCUMENT, "mutants"))
        .iter()
        .map(|entry| {
            let mutants = array(member(entry, "mutants"))
                .iter()
                .map(|mutant| Mutant {
                    kind: string(member(mutant, "kind")),
                    file: string(member(mutant, "file")),
                    replacements: array(member(mutant, "replacements"))
                        .iter()
                        .map(|pair| match array(pair) {
                            [old, new] => (string(old), string(new)),
                            other => panic!("a replacement is a pair, not {other:?}"),
                        })
                        .collect(),
                })
                .collect();
            (string(member(entry, "entry")), mutants)
        })
        .collect()
}

/// `mutated` returns the checkout's file at `path` with each replacement applied in order, each to a
/// text that occurs exactly once at that step. On the first mismatch, `mutated` returns an error
/// naming the old text, its match count and `path`. When `keep` is true, `mutated` appends the old
/// texts in a trailing item `kept_elsewhere`, outside the mutated entry's item, so a check that only
/// searched for the text would accept the mutant; a file-scoped entry passes `keep` false, since the
/// trailer would add an occurrence inside its scope.
pub(crate) fn mutated(
    path: &str,
    replacements: &[(&str, &str)],
    keep: bool,
) -> Result<String, String> {
    let mut text = read_repo(path);
    for (old, new) in replacements {
        let count = text.matches(old).count();
        if count != 1 {
            return Err(format!("{old:?} occurs {count} times in {path}"));
        }
        text = text.replace(old, new);
    }
    if keep {
        text.push_str("\nfn kept_elsewhere() {\n");
        for (old, _) in replacements {
            text.push_str(old);
        }
        text.push_str("\n}\n");
    }
    Ok(text)
}

#[test]
fn every_binding_entry_holds_and_each_of_its_mutants_drifts() {
    assert_eq!(
        transcription_drift(&EXPECTED, &ROOT).expect("the sources read"),
        Vec::<String>::new()
    );
    let ids: Vec<&str> = entries().into_iter().map(|(id, _)| id).collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(ids.len(), unique.len());
    let mutants = table();
    let named: BTreeSet<&str> = mutants.iter().map(|(name, _)| *name).collect();
    assert_eq!(named, unique);
    let unmutated: Vec<&str> = mutants
        .iter()
        .filter(|(_, list)| list.is_empty())
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        unmutated,
        Vec::<&str>::new(),
        "every binding entry has a mutant"
    );
    let kinds: BTreeSet<&str> = mutants
        .iter()
        .flat_map(|(_, list)| list.iter().map(|mutant| mutant.kind))
        .collect();
    let required = BTreeSet::from(["moved", "missing", "duplicated", "masked", "weakened"]);
    assert!(kinds.is_superset(&required), "{kinds:?}");
    let relaxed = super::text("Relaxed");
    let mut strong: Vec<&str> = entries()
        .into_iter()
        .filter(|(_, binding)| {
            array(member(binding, "orderings"))
                .iter()
                .any(|ordering| ordering != &relaxed)
        })
        .map(|(id, _)| id)
        .collect();
    strong.sort_unstable();
    let unweakened: Vec<&str> = strong
        .into_iter()
        .filter(|name| {
            !mutants
                .iter()
                .filter(|(entry, _)| entry == name)
                .flat_map(|(_, list)| list)
                .any(|mutant| mutant.kind == "weakened")
        })
        .collect();
    assert_eq!(
        unweakened,
        Vec::<&str>::new(),
        "every binding stronger than Relaxed has an ordering-change mutant"
    );
    let total: usize = mutants.iter().map(|(_, list)| list.len()).sum();
    assert_eq!((mutants.len(), total), (62, 87));
    let checkout = Checkout::new("mutants", &transcription_files(&EXPECTED));
    let mut undrifted = Vec::new();
    for (name, list) in &mutants {
        let binding = entry(name);
        for mutant in list {
            let scoped = ["production", "kernel"]
                .iter()
                .filter_map(|side| object(binding).get(side))
                .filter(|site| truthy(site))
                .all(|site| truthy(member(site, "scope")));
            let drift = match mutated(mutant.file, &mutant.replacements, scoped) {
                Ok(changed) => checkout.drift(mutant.file, &changed),
                Err(stale) => {
                    undrifted.push(format!("{name} {}: {stale}", mutant.kind));
                    continue;
                }
            };
            let (_, symptom) = SYMPTOM
                .iter()
                .find(|(kind, _)| *kind == mutant.kind)
                .unwrap_or_else(|| panic!("{name}: no symptom for the kind {}", mutant.kind));
            let symptom = if ["lost", "missing", "duplicated"].contains(&mutant.kind) {
                let side = if mutant.file.starts_with("crates/") {
                    "production"
                } else {
                    "kernel"
                };
                format!(
                    " {}{symptom}",
                    string(member(member(binding, side), "call"))
                )
            } else {
                (*symptom).to_owned()
            };
            let prefix = format!("{name}: ");
            if !drift
                .iter()
                .any(|line| line.starts_with(&prefix) && line.contains(&symptom))
            {
                undrifted.push(format!("{name} {}: {drift:?}", mutant.kind));
            }
        }
    }
    assert_eq!(undrifted, Vec::<String>::new());
}
