//! The module checks a hardware manifest's `packages` object and lists the open items that keep its
//! packages uncredited.
//!
//! [`check`] reads manifest members in a fixed order and returns at the first defect. A
//! [`Kind::Refused`](super::Kind) refusal carries the sentence `malformed packages: <message>`. A shape
//! fault names the member by its path from `the manifest`.

use std::sync::LazyLock;

use regex::Regex;

use super::{Injection, Refusal, WITNESS};
use crate::classes;
use crate::hit_gate::binding::{got, item, listed, member, object, under};
use crate::hit_gate::integer;
use crate::hit_gate::statistics::{fault, shown};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::{Text, text};

/// The recovery class of every package: a reset or a kill recovers warm on its own volume.
const WARM: &str = "same-host-restart";
/// The largest repeat count a package interface declares.
pub const MAX_REPEATS: u64 = 64;
/// The five kinds of verdict an admitted repeat takes.
pub const KINDS: [&str; 5] = [
    "safety",
    "containment",
    "retention",
    "progress",
    "residuals",
];
const TOP_KEYS: [&str; 5] = ["interface", "credit", "owner", "packages", "excluded"];
const INTERFACE_KEYS: [&str; 7] = [
    "repeats",
    "run_identity",
    "readiness",
    "restoration",
    "stop",
    "witness",
    "legs",
];
const PACKAGE_KEYS: [&str; 10] = [
    "class",
    "recovery",
    "injection",
    "profile",
    "role",
    "case",
    "persistence",
    "proxy",
    "authority",
    "unrun",
];
const RUN_IDENTITY: &str = "{campaign}-{package}-r{repeat}";
pub(super) const MANIFEST: &str = "the manifest";
const PLATFORMS: &str = "the manifest.platforms";
const PROFILES: &str = "the manifest.profiles";
pub(super) const PACKAGES: &str = "the manifest.packages";
const CUSTODY: &str = "no repeat binds the host's reservation and a clear custody check at its start, \
                       so a direct lane run establishes no host exclusion";

/// A leg word: one or more printable ASCII characters other than the space.
static WORD: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\A(?:[!-~]+)\z"));

/// The least repeat number, and the least repeat count a package interface declares.
pub(super) static ONE: LazyLock<Integer> = LazyLock::new(|| Integer::from(1_u64));
pub(super) static HIGHEST: LazyLock<Integer> = LazyLock::new(|| Integer::from(MAX_REPEATS));

pub(super) fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn need(holds: bool, message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    if holds {
        Ok(())
    } else {
        Err(malformed(message()))
    }
}

fn malformed(message: impl Into<Text>) -> Refusal {
    Refusal::refused(text!("malformed packages: ", message.into()))
}

fn filled_text(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text),
        _ => None,
    }
}

pub(super) fn only(object: &Object, keys: &[&str]) -> bool {
    object
        .iter()
        .all(|(key, _)| keys.iter().any(|name| *key == *name))
}

/// An object holds each key once, so equal counts with every key among `keys` give equal key sets.
fn keyed(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && only(object, keys)
}

pub(super) fn keyed_object<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Object> {
    match value {
        Value::Object(object) if keyed(object, keys) => Some(object),
        _ => None,
    }
}

/// The members of a `packages` object that passed its top-level conditions.
struct Top<'a> {
    whole: &'a Object,
    packages: &'a Object,
    excluded: &'a Object,
}

/// `check` returns the open items of the manifest `document` in the order it finds them: each
/// unsupported platform row, then for each package its profile's rows other than `runs`, the items of
/// [`gaps`] that the list does not hold yet, and its unrun legs. Where a member breaks a condition,
/// `check` returns the first refusal or fault. `document` must satisfy the JSON reader's nesting limit
/// of [`crate::json::MAX_DEPTH`] levels.
pub fn check(document: &Value) -> Result<Vec<Text>, Refusal> {
    let document = object(document, MANIFEST)?;
    let top = top(document.get("packages"))?;
    let platforms = member(document, "platforms", MANIFEST)?;
    let profiles = member(document, "profiles", MANIFEST)?;
    let mut open = unsupported(platforms)?;
    for (name, package) in top.packages.iter() {
        package_items(&top, profiles, name, package, &mut open)?;
    }
    Ok(open)
}

/// `top` returns the first refusal among the conditions on the members of `packages`.
fn top(section: Option<&Value>) -> Result<Top<'_>, Refusal> {
    let whole = section.and_then(|value| keyed_object(value, &TOP_KEYS));
    let whole = whole.ok_or_else(|| malformed("top-level keys"))?;
    let interface = keyed_object(got(whole, "interface"), &INTERFACE_KEYS);
    let interface = interface.ok_or_else(|| malformed("interface keys"))?;
    let repeats = got(interface, "repeats");
    need(
        *repeats == Value::Null || integer(repeats, Some(&ONE), Some(&HIGHEST)),
        || {
            Text::from(format!(
                "repeats is a count from 1 to {MAX_REPEATS} or null"
            ))
        },
    )?;
    need(
        python::equal(got(interface, "run_identity"), &string(RUN_IDENTITY)),
        || Text::from("run identity"),
    )?;
    need(
        ["readiness", "restoration"]
            .iter()
            .all(|key| filled_text(got(interface, key)).is_some()),
        || Text::from("readiness and restoration"),
    )?;
    need(
        matches!(got(interface, "stop"), Value::Array(stop)
            if !stop.is_empty() && stop.iter().all(|item| filled_text(item).is_some())),
        || Text::from("stop roster"),
    )?;
    let witness = Value::Array(WITNESS.iter().map(|name| string(name)).collect());
    need(python::equal(got(interface, "witness"), &witness), || {
        Text::from(format!("witness names {}", python::repr(&witness)))
    })?;
    need(legs(got(interface, "legs")), || {
        Text::from(
            "legs is null or the qualified authority and coverage words, neither the fixture authority \
             nor the harness-built coverage",
        )
    })?;
    need(*got(whole, "credit") == Value::Null, || {
        Text::from(
            "the credit interface is null: this judge binds no native class and credit interface",
        )
    })?;
    need(filled_text(got(whole, "owner")).is_some(), || {
        Text::from("owner")
    })?;
    let excluded = match got(whole, "excluded") {
        Value::Object(excluded)
            if excluded
                .iter()
                .all(|(_, owner)| filled_text(owner).is_some()) =>
        {
            Some(excluded)
        }
        _ => None,
    };
    let excluded = excluded.ok_or_else(|| malformed("excluded packages name their owners"))?;
    let packages = match got(whole, "packages") {
        Value::Object(packages) if !packages.is_empty() => Some(packages),
        _ => None,
    };
    let packages = packages.ok_or_else(|| malformed("packages"))?;
    Ok(Top {
        whole,
        packages,
        excluded,
    })
}

fn legs(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Object(words) => {
            keyed(words, &["authority", "coverage"])
                && words.iter().all(|(_, word)| {
                    matches!(word, Value::String(word)
                        if word.to_str().is_some_and(|word| WORD.is_match(word)))
                })
                && !python::equal(got(words, "authority"), &string("fixture"))
                && !python::equal(got(words, "coverage"), &string("harness"))
        }
        _ => false,
    }
}

fn unsupported(platforms: &Value) -> Result<Vec<Text>, Refusal> {
    let mut open = Vec::new();
    for (name, row) in object(platforms, PLATFORMS)?.iter() {
        let path = format!("{PLATFORMS}.{name}");
        if !python::truthy(member(object(row, &path)?, "supported", &path)?) {
            open.push(text!("platform row ", name, " is unsupported"));
        }
    }
    Ok(open)
}

/// `package_items` appends the open items of package `name` to `open`, or returns the first refusal or
/// fault among the conditions on the package. It compares every item of [`gaps`] with `open` before
/// appending any that `open` lacks.
fn package_items(
    top: &Top<'_>,
    profiles: &Value,
    name: &Text,
    package: &Value,
    open: &mut Vec<Text>,
) -> Result<(), Refusal> {
    let package = keyed_object(package, &PACKAGE_KEYS)
        .ok_or_else(|| malformed(text!("package ", name, " keys")))?;
    let fields = ["profile", "role", "case"].map(|key| filled_text(got(package, key)));
    let [Some(profile_name), Some(role), Some(case)] = fields else {
        return Err(malformed(text!(
            "package ",
            name,
            " profile, role and case"
        )));
    };
    let profile_path = format!("{PROFILES}.{profile_name}");
    let profile = match object(profiles, PROFILES)?.get_text(profile_name) {
        Some(profile) => under(profile, &profile_path)?,
        None => None,
    };
    if let Some(rows) = profile.and_then(|profile| profile.get("platforms")) {
        let path = format!("{profile_path}.platforms");
        for (row, disposition) in object(rows, &path)?.iter() {
            if !python::equal(disposition, &string("runs")) {
                open.push(text!(
                    "package ",
                    name,
                    "'s profile ",
                    profile_name,
                    " is ",
                    python::str_of(disposition),
                    " on platform row ",
                    row
                ));
            }
        }
    }
    need(top.excluded.get_text(name).is_none(), || {
        text!("package ", name, " is also excluded")
    })?;
    let given = got(package, "injection");
    let injection = match given {
        Value::String(given) => Injection::named(given),
        _ => None,
    };
    let injection = injection
        .ok_or_else(|| malformed(text!("package ", name, " injection ", python::repr(given))))?;
    let label = Text::from(injection.label());
    let class = got(package, "class");
    need(python::equal(class, &Value::String(label.clone())), || {
        text!(
            "package ",
            name,
            " labels its ",
            injection.name(),
            " injection ",
            python::repr(class),
            ", not ",
            label.repr()
        )
    })?;
    let recovery = got(package, "recovery");
    need(python::equal(recovery, &string(WARM)), || {
        text!(
            "package ",
            name,
            " recovers by ",
            python::repr(recovery),
            ": a reset or kill recovers warm as ",
            WARM,
            ", and cold replacement is the actual-volume-loss control"
        )
    })?;
    let (case_path, case_entry) =
        one_case(profile, &profile_path, role, case)?.ok_or_else(|| {
            malformed(text!(
                "package ",
                name,
                " names no one-role, one-case profile running ",
                case.repr()
            ))
        })?;
    let witnesses = member(case_entry, "witnesses", &case_path)?;
    let declared = declares(witnesses, &format!("{case_path}.witnesses"), injection)?;
    need(declared, || {
        text!(
            "package ",
            name,
            "'s case declares no witness for one of its lines"
        )
    })?;
    need(
        ["persistence", "proxy"]
            .iter()
            .all(|key| filled_text(got(package, key)).is_some()),
        || text!("package ", name, " persistence and proxy"),
    )?;
    let authority = match got(package, "authority") {
        Value::Null => true,
        Value::Object(authority) => {
            keyed(authority, &["approver", "injection"])
                && filled_text(got(authority, "approver")).is_some()
                && python::equal(got(authority, "injection"), given)
        }
        _ => false,
    };
    need(authority, || {
        text!(
            "package ",
            name,
            " authority is null or an approver of its own injection"
        )
    })?;
    let unrun = match got(package, "unrun") {
        Value::Object(unrun) if unrun.iter().all(|(_, why)| filled_text(why).is_some()) => {
            Some(unrun)
        }
        _ => None,
    };
    let unrun = unrun.ok_or_else(|| malformed(text!("package ", name, " unrun legs")))?;
    let mut fresh = package_gaps(top.whole, name)?;
    fresh.retain(|item| !open.contains(item));
    open.extend(fresh);
    for (leg, why) in unrun.iter() {
        open.push(text!(
            "package ",
            name,
            " leg ",
            leg,
            " is unrun: ",
            python::str_of(why)
        ));
    }
    Ok(())
}

/// `one_case` returns the path and the entry of the last case of role `role_name` in `profile` where every
/// case of the role has the id `case` and the profile has that one role, or `None`. A case id stands as a
/// key, so an id that is an array or an object gives a fault.
fn one_case<'a>(
    profile: Option<&'a Object>,
    profile_path: &str,
    role_name: &Text,
    case: &Text,
) -> Result<Option<(String, &'a Object)>, Refusal> {
    let roles_path = format!("{profile_path}.roles");
    let roles = match profile.and_then(|profile| profile.get("roles")) {
        Some(roles) => Some(object(roles, &roles_path)?),
        None => None,
    };
    let role_path = format!("{roles_path}.{role_name}");
    let role = match roles.and_then(|roles| roles.get_text(role_name)) {
        Some(role) => under(role, &role_path)?,
        None => None,
    };
    let cases_path = format!("{role_path}.cases");
    let wanted = Value::String(case.clone());
    let mut alike = true;
    let mut last = None;
    for (at, entry) in listed(role.and_then(|role| role.get("cases")), &cases_path)?
        .iter()
        .enumerate()
    {
        let entry = item(entry, &cases_path, at)?;
        let path = format!("{cases_path}[{at}]");
        let id = member(entry, "id", &path)?;
        if let Value::Array(_) | Value::Object(_) = id {
            return Err(fault(format!(
                "{path}.id is no key: {}",
                python::type_name(id)
            )));
        }
        alike &= python::equal(id, &wanted);
        last = Some((path, entry));
    }
    let one_role = roles.is_some_and(|roles| roles.len() == 1);
    Ok(last.filter(|_| alike && one_role))
}

/// `declares` scans `witnesses` for each name of [`WITNESS`] and then for the injection's label, and
/// returns `Ok(false)` at the first scan that finds no member starting with `observe: <name> `. Each scan
/// stops at its first such member; a member a scan reaches that is no text gives a fault.
fn declares(witnesses: &Value, path: &str, injection: Injection) -> Result<bool, Refusal> {
    if !matches!(
        witnesses,
        Value::Array(_) | Value::Object(_) | Value::String(_)
    ) {
        return Err(fault(format!(
            "{path} cannot be iterated: {}",
            shown(witnesses)
        )));
    }
    for line in WITNESS.into_iter().chain([injection.label()]) {
        let prefix = Text::from(format!("observe: {line} "));
        let found = match witnesses {
            Value::Array(members) => {
                let mut found = false;
                for (at, entry) in members.iter().enumerate() {
                    let Value::String(witness) = entry else {
                        return Err(fault(format!("{path}[{at}] is no text: {}", shown(entry))));
                    };
                    if witness.starts_with(&prefix) {
                        found = true;
                        break;
                    }
                }
                found
            }
            Value::Object(object) => object.iter().any(|(key, _)| key.starts_with(&prefix)),
            // A text's members are its single code points, and every prefix holds more than one.
            _ => false,
        };
        if !found {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `gaps` returns the open items that keep package `name` of `section`, the `packages` object of a
/// manifest that [`check`] took, uncredited whatever its repeats show, in this order: a missing repeat
/// count, missing legs, the native class and credit interface with the owners, a missing injection
/// authority, the unbound restoration record, and the host's unbound custody. The third, fifth and sixth
/// stand in every state. `gaps` returns a fault where a member it reads is missing, or is no object where
/// it reads one.
pub fn gaps(section: &Value, name: &Text) -> Result<Vec<Text>, Refusal> {
    package_gaps(object(section, PACKAGES)?, name)
}

fn package_gaps(section: &Object, name: &Text) -> Result<Vec<Text>, Refusal> {
    let packages_path = format!("{PACKAGES}.packages");
    let packages = object(member(section, "packages", PACKAGES)?, &packages_path)?;
    let package_path = format!("{packages_path}.{name}");
    let package = packages
        .get_text(name)
        .ok_or_else(|| fault(format!("{package_path} is missing")))?;
    let interface_path = format!("{PACKAGES}.interface");
    let interface = object(member(section, "interface", PACKAGES)?, &interface_path)?;
    let mut items = Vec::new();
    if *member(interface, "repeats", &interface_path)? == Value::Null {
        items.push(Text::from("the package interface declares no repeat count"));
    }
    if *member(interface, "legs", &interface_path)? == Value::Null {
        items.push(Text::from(
            "the package interface declares no qualified authority and coverage legs, so a repeat \
             recovered under a fixture authority and harness-built coverage earns no credit",
        ));
    }
    let owner = member(section, "owner", PACKAGES)?;
    items.push(text!(
        "no native class and credit interface: ",
        python::str_of(owner)
    ));
    let package = object(package, &package_path)?;
    if *member(package, "authority", &package_path)? == Value::Null {
        items.push(text!("package ", name, " declares no injection authority"));
    }
    let killed = python::equal(
        member(package, "injection", &package_path)?,
        &string(Injection::Sigkill.name()),
    );
    items.push(text!(
        "package ",
        name,
        " binds no record of each repeat's restoration outcome",
        if killed {
            " or of the deployment owner's containment of the killed child's DMA"
        } else {
            ""
        }
    ));
    items.push(Text::from(CUSTODY));
    Ok(items)
}

/// `credit` is true where `open` and `reasons` are empty, `kinds` holds a member, and every value of
/// `kinds` equals the text `pass`. `kinds` holds the package's verdict of each kind of [`KINDS`], and
/// `credit` reads its values alone.
#[must_use]
pub fn credit(open: &[Text], reasons: &[Text], kinds: &Object) -> bool {
    let pass = string("pass");
    open.is_empty()
        && reasons.is_empty()
        && !kinds.is_empty()
        && kinds
            .iter()
            .all(|(_, verdict)| python::equal(verdict, &pass))
}

#[cfg(test)]
#[path = "packages_tests.rs"]
mod tests;
