//! [`registry_rows`] checks a manifest's profiles against the hardware-privileged rows of the ignore
//! registry in the caller's process, through the selector library's loaders.
//!
//! The caller trusts the checkout at `root`. The loaders read all three files with the caller's
//! authority through [`selector::read`](crate::selector::read), which rejects a symbolic link in the
//! final path component and bounds each read. `registry_rows` derives its input paths from `root`.

use std::io;
use std::path::Path;

use crate::hardware_lane;
use crate::json::{Object, Value};
use crate::python::repr;
use crate::selector::{self, Registry, load_inventory, load_registry};
use crate::text::{Text, text};

const CFG: &str = "ordinary";
const TARGET: &str = "kestrike";
const CLASS: &str = "hardware-privileged";

/// `registry_rows` returns the registry's rows of cfg `ordinary`, target `kestrike` and class
/// `hardware-privileged`, by `id`, where their ids are exactly the `id` of each `cases` entry of each
/// role of each profile of `profiles`. It resolves `<root>/scripts` through its links and reads
/// `test-inventory.json` and `test-registry.json` there and `verification/obligations.json` beside
/// that directory: the inventory and the catalog once, and the registry once for the declared
/// inventory and once more under the inventory's `baseline`.
///
/// # Errors
///
/// [`hardware_lane::Error::Refused`] with `the registry was refused: <sentence>` for a refusal of
/// either loader, and with `the profiles and the hardware-privileged registry rows differ: <list>`,
/// the ids one set alone holds, sorted, where the two sets differ.
/// [`hardware_lane::Error::System`] for a `scripts` directory that cannot be resolved, a fault of a
/// loader, and `profiles` of another shape: a value that is no object where a profile, its `roles`,
/// a role or a case stands, `cases` that is no array, and an `id` that is absent or no text.
pub fn registry_rows(root: &Path, profiles: &Value) -> Result<Object, hardware_lane::Error> {
    rows_through(root, profiles, load_inventory, load_registry)
}

fn rows_through(
    root: &Path,
    profiles: &Value,
    load_inventory: impl FnOnce(&Path, &Path, &Path) -> Result<Value, selector::Error>,
    load_registry: impl FnOnce(&Path, &str) -> Result<Registry, selector::Error>,
) -> Result<Object, hardware_lane::Error> {
    let scripts = std::fs::canonicalize(root.join("scripts")).map_err(|error| {
        system(text!(
            "the scripts directory of ",
            root,
            " cannot be resolved: ",
            error.to_string()
        ))
    })?;
    let inventory_path = scripts.join("test-inventory.json");
    let registry_path = scripts.join("test-registry.json");
    let catalog = scripts
        .parent()
        .unwrap_or(Path::new("/"))
        .join("verification")
        .join("obligations.json");
    let loaded = |error: selector::Error| match error {
        selector::Error::Refused(refusal) => {
            hardware_lane::Error::Refused(text!("the registry was refused: ", refusal.reason()))
        }
        selector::Error::Fault(sentence) => {
            system(text!("the registry's check failed: ", sentence))
        }
    };
    let inventory = load_inventory(&inventory_path, &registry_path, &catalog).map_err(loaded)?;
    let baseline = match &inventory {
        Value::Object(inventory) => match inventory.get("baseline") {
            Some(Value::String(baseline)) => baseline.to_str(),
            _ => None,
        },
        _ => None,
    };
    let baseline =
        baseline.ok_or_else(|| system(Text::from("the declared inventory holds no baseline")))?;
    let registry = load_registry(&registry_path, baseline).map_err(loaded)?;
    let mut rows = Object::new();
    for row in registry.rows() {
        let key = row.key();
        if key.cfg == CFG && key.target == TARGET && row.class() == CLASS {
            rows.insert(key.id.clone(), Value::Object(row.object().clone()));
        }
    }
    let mut declared: Vec<Text> = Vec::new();
    for (profile_name, profile) in members(profiles, &Text::from("the profiles"))?.iter() {
        let at = text!("the profile ", profile_name);
        let roles = member(members(profile, &at)?, "roles", &at)?;
        for (role_name, role) in members(roles, &text!(&at, "'s roles"))?.iter() {
            let at = text!("the role ", profile_name, "/", role_name);
            let Value::Array(cases) = member(members(role, &at)?, "cases", &at)? else {
                return Err(system(text!(at, "'s cases are no array")));
            };
            for case in cases {
                let at = text!("a case of ", &at);
                let Value::String(id) = member(members(case, &at)?, "id", &at)? else {
                    return Err(system(text!(at, " holds an id that is no text")));
                };
                declared.push(id.clone());
            }
        }
    }
    let mut differing: Vec<&Text> = declared
        .iter()
        .filter(|id| rows.get_text(id).is_none())
        .chain(
            rows.iter()
                .map(|(id, _)| id)
                .filter(|id| !declared.contains(id)),
        )
        .collect();
    if differing.is_empty() {
        return Ok(rows);
    }
    differing.sort_by(|a, b| a.code_points().cmp(b.code_points()));
    differing.dedup();
    let listed = Value::Array(differing.into_iter().cloned().map(Value::String).collect());
    Err(hardware_lane::Error::Refused(text!(
        "the profiles and the hardware-privileged registry rows differ: ",
        repr(&listed)
    )))
}

fn members<'v>(value: &'v Value, at: &Text) -> Result<&'v Object, hardware_lane::Error> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(system(text!(at, " is no object"))),
    }
}

fn member<'v>(
    object: &'v Object,
    name: &str,
    at: &Text,
) -> Result<&'v Value, hardware_lane::Error> {
    object
        .get(name)
        .ok_or_else(|| system(text!(at, " holds no ", name)))
}

fn system(sentence: Text) -> hardware_lane::Error {
    hardware_lane::Error::System(io::Error::other(sentence.to_string()))
}

#[cfg(test)]
#[path = "registry_tests.rs"]
pub(super) mod tests;
