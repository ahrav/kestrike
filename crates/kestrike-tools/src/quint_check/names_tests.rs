//! The registry `verification/quint/expected.json` names each case with its outcome, and a case's name
//! names its family. The cases hold the runner's declarations to both.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};
use std::sync::LazyLock;

use super::case_tests::{array, count, object, text, texts};
use super::dispatch::{ORDER, family_names};
use super::*;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

/// `Born` represents one `families` entry in `tests/quint_starts/born_in_rust.json`, the list of the
/// families with no row recorded from the Python runner. `cases` is the count the entry states, which
/// the cases of this module hold to the runner's declarations; `tests/quint_starts/mod.rs` states what a
/// listed family owes.
pub(crate) struct Born {
    pub(crate) family: String,
    pub(crate) cases: usize,
    pub(crate) models: Vec<String>,
}

pub(crate) fn born() -> Vec<Born> {
    let list = include_str!("../../tests/quint_starts/born_in_rust.json");
    let list = json::parse_unique(list).unwrap();
    let row = |row: &Value| {
        let member = |key| object(row).get(key).unwrap();
        let cases = count(member("cases")).unwrap().to_string();
        Born {
            family: text(member("family")).into(),
            cases: cases.parse().unwrap(),
            models: texts(member("models")),
        }
    };
    let families = object(&list).get("families").unwrap();
    array(families).iter().map(row).collect()
}

pub(super) struct Added {
    pub(super) family: String,
    pub(super) name: String,
    /// `after` names a case in the same family, either from the recording or from an earlier
    /// `added_cases.json` row.
    pub(super) after: String,
}

pub(super) static ADDED: LazyLock<Vec<Added>> = LazyLock::new(|| {
    let document = json::parse_unique(include_str!("added_cases.json")).unwrap();
    array(object(&document).get("cases").unwrap())
        .iter()
        .map(|row| {
            let member = |key| text(object(row).get(key).unwrap()).to_owned();
            Added {
                family: member("family"),
                name: member("name"),
                after: member("after"),
            }
        })
        .collect()
});

pub(super) fn added(name: &str) -> bool {
    ADDED.iter().any(|case| case.name == name)
}

const REGISTRY: &str = include_str!("../../../../verification/quint/expected.json");

/// `owner` returns the family that a case's name names: the family whose name and a hyphen start
/// it, `capture` for the two cases of that family's counterexample, and otherwise `session`,
/// whose cases stand without a prefix.
fn owner(name: &str) -> &'static str {
    let prefixed = |family: &&str| {
        name.strip_prefix(family)
            .is_some_and(|s| s.starts_with('-'))
    };
    let mut owners = family_names().filter(prefixed);
    let owner = owners.next();
    assert!(owners.next().is_none(), "ambiguous family for {name}");
    let bare = match name {
        "cxT1" | "cxT1-reachable" => "capture",
        _ => "session",
    };
    owner.unwrap_or(bare)
}

fn source() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

/// The families of the registry's case names are the families of each table, the listing holds
/// each case under the family its name names, and the modules generate their cases in the order
/// of [`ORDER`], each module's cases together.
#[test]
fn each_table_holds_the_families_that_the_registry_s_case_names_name() {
    let pin = json::parse_unique(REGISTRY).unwrap();
    let pinned = object(object(&pin).get("cases").unwrap()).iter();
    let wanted: BTreeSet<_> = pinned
        .map(|(name, _)| owner(name.to_str().unwrap()))
        .collect();
    let tables = [
        ("DISPATCH", DISPATCH.0.iter().map(|r| r.0).collect()),
        ("ORDER", family_names().collect()),
        ("RUN_TABLE", RUN_TABLE.to_vec()),
    ];
    for (table, mut names) in tables as [(&str, Vec<&str>); 3] {
        names.sort_unstable();
        assert!(names.iter().eq(&wanted), "{table}: {names:?}");
    }
    assert!(DISPATCH.0.windows(2).all(|pair| pair[0].0 < pair[1].0));

    let generated = DISPATCH.cases(&source()).unwrap();
    let mut modules = Vec::new();
    for f in generated.iter().map(Case::fields) {
        assert_eq!(f.family, owner(&f.name), "{}", f.name);
        let group = ORDER.iter().find(|g| g.contains(&f.family.as_str()));
        modules.push(group.unwrap()[0]);
    }
    modules.dedup();
    let order = "session detect tenure prefix coverage capture preserve suffix fill watchdog put \
                 identity board read burst escrow mempool custody settle episode claims pool gate \
                 grace window visit reclaim extent watermark loss lookup allowance report creation \
                 endbind standbys parked register marklog mint saturation keyops join binder overlap starting \
                 siblings reopen payload rewrite tail displaced shell following tails unread";
    assert_eq!(modules, order.split(' ').collect::<Vec<_>>());
    for family in &born() {
        let own = generated.iter().map(Case::fields);
        let own = own.filter(|f| f.family == family.family).count();
        assert!(own > 0 && own == family.cases, "{}: {own}", family.family);
    }
    let mut once = BTreeSet::new();
    for case in &*ADDED {
        assert!(once.insert(&case.name), "{} has two rows", case.name);
        let at = generated.iter().position(|c| c.fields().name == case.name);
        let at = at.unwrap_or_else(|| panic!("no case is named {}", case.name));
        let ahead = generated[..at].last().map(|c| c.fields().name.as_str());
        assert_eq!(ahead, Some(case.after.as_str()), "{}", case.name);
        assert_eq!(generated[at].fields().family, case.family, "{}", case.name);
    }
}

#[test]
fn the_registry_and_the_models_on_disk_hold_each_listed_count_and_file() {
    let pin = json::parse_unique(REGISTRY).unwrap();
    let member = |key| object(&pin).get(key).unwrap();
    let mut tests: Vec<&str> = array(member("tests")).iter().map(text).collect();
    let cases = object(member("cases")).iter();
    let mut cases: Vec<&str> = cases.map(|(name, _)| name.to_str().unwrap()).collect();
    let generated = DISPATCH.cases(&source()).unwrap();
    let mut names: Vec<&str> = generated.iter().map(|c| c.fields().name.as_str()).collect();
    for held in [&mut tests, &mut cases, &mut names] {
        held.sort_unstable();
    }
    assert_eq!(tests, names);
    assert_eq!(cases, names);
    let mut models = Vec::new();
    for family in born() {
        let prefix = format!("{}-", family.family);
        let own = generated.iter().map(Case::fields);
        let own = own.filter(|f| f.family == family.family);
        assert!(own.clone().all(|f| f.name.starts_with(&prefix)), "{prefix}");
        let prefixed = names.iter().filter(|name| name.starts_with(&prefix));
        assert_eq!(
            (own.count(), prefixed.count()),
            (family.cases, family.cases)
        );
        for model in &family.models {
            assert!(source().join(model).is_file(), "{model}");
        }
        let read = READ.get(family.family.as_str()).cloned();
        models.push((family.family, family.models, read.unwrap_or_default()));
    }
    assert_eq!(own_models(&models), Ok(()));
    assert_eq!(unread(&source()), Vec::<String>::new());
}

/// A family's name, the `models` its list entry names and the model files its cases read.
type Models = (String, Vec<String>, BTreeSet<String>);

static READ: LazyLock<BTreeMap<String, BTreeSet<String>>> = LazyLock::new(|| {
    let mut read: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for case in DISPATCH.cases(&source()).unwrap() {
        let texts = DISPATCH.inputs(&case, &source()).unwrap();
        let names = texts.into_iter().map(|(name, _)| name);
        let models = names.filter(|name| name != "case.qnt" && name.ends_with(".qnt"));
        let family = case.fields().family.clone();
        read.entry(family).or_default().extend(models);
    }
    read
});

fn unread(directory: &Path) -> Vec<String> {
    let entries = fs::read_dir(directory).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let models: BTreeSet<String> = names.filter(|name| name.ends_with(".qnt")).collect();
    let read = |model: &String| READ.values().any(|models| models.contains(model));
    models.into_iter().filter(|model| !read(model)).collect()
}

#[test]
fn a_model_file_that_no_case_of_the_dispatch_reads_is_named() {
    let dir = Scratch::new("orphan-model");
    for entry in fs::read_dir(source()).unwrap() {
        fs::write(dir.0.join(entry.unwrap().file_name()), "").unwrap();
    }
    assert_eq!(unread(&dir.0), Vec::<String>::new());
    fs::write(dir.0.join("orphan.qnt"), "module orphan {}\n").unwrap();
    fs::write(dir.0.join("orphan.txt"), "").unwrap();
    fs::create_dir(dir.0.join("below")).unwrap();
    fs::write(dir.0.join("below/inner.qnt"), "").unwrap();
    assert_eq!(unread(&dir.0), ["orphan.qnt"]);
}

/// `own_models` accepts families whose listed models are `.qnt` file names of one path component, each
/// listed once across all families, and whose listed set equals the set the family's cases read.
fn own_models(families: &[Models]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for (family, listed, read) in families {
        for model in listed {
            let mut parts = Path::new(model).components();
            let parts = (parts.next(), parts.next());
            let single =
                matches!(parts, (Some(Component::Normal(part)), None) if part == model.as_str());
            if !single || !model.ends_with(".qnt") {
                return Err(format!("{family}: {model} is no model file name"));
            }
            if !seen.insert(model) {
                return Err(format!("{family}: {model} is listed twice"));
            }
        }
        let listed: BTreeSet<&String> = listed.iter().collect();
        if listed != read.iter().collect() {
            return Err(format!(
                "{family}: the list names {listed:?} and the cases read {read:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_listed_model_other_than_the_one_its_family_reads_is_refused() {
    fn row(family: &str, listed: &[&str], read: &[&str]) -> Models {
        let owned = |name: &&str| (*name).to_owned();
        let listed = listed.iter().map(owned).collect();
        (family.into(), listed, read.iter().map(owned).collect())
    }
    let own = ["starting.qnt"];
    let starting = |listed: &[&str]| row("starting", listed, &own);
    assert_eq!(own_models(&[]), Ok(()));
    assert_eq!(own_models(&[starting(&own)]), Ok(()));
    let pair = row("pair", &["b.qnt", "a.qnt"], &["a.qnt", "b.qnt"]);
    assert_eq!(own_models(&[starting(&own), pair]), Ok(()));
    let refused = |families: &[Models], words: &str| {
        let fault = own_models(families).unwrap_err();
        assert!(fault.contains(words), "{fault}");
    };
    let read = "starting: the list names";
    refused(&[starting(&["session.qnt"])], read);
    refused(&[starting(&[])], read);
    refused(&[starting(&["starting.qnt", "session.qnt"])], read);
    let twice = "starting.qnt is listed twice";
    refused(&[starting(&["starting.qnt", "starting.qnt"])], twice);
    let later = row("later", &own, &own);
    refused(&[starting(&own), later], &format!("later: {twice}"));
    for name in [
        "../quint/starting.qnt",
        "sub/starting.qnt",
        "/starting.qnt",
        "./starting.qnt",
        "starting.qnt/",
        "..",
        "starting",
    ] {
        let words = format!("starting: {name} is no model file name");
        refused(&[starting(&[name])], &words);
    }
}

fn outcome(case: &Case) -> String {
    let f = case.fields();
    let expected = match f.expected {
        Expected::Ok => "ok",
        Expected::Violation => "violation",
    };
    if f.command == Command::Tlc {
        let property = f
            .invariant
            .as_deref()
            .filter(|p| !p.is_empty())
            .or(f.temporal.as_deref())
            .unwrap();
        format!("{expected} {property}")
    } else {
        expected.into()
    }
}

fn compare(pin: &Object, cases: &[Case], registered: &[&str]) -> Result<(), String> {
    let mut pinned = BTreeMap::new();
    for (key, v) in pin.iter() {
        let name = key.to_str().unwrap();
        let family = owner(name);
        if registered.contains(&family) {
            pinned.insert(
                (family, name),
                text(object(v).get("outcome").unwrap()).to_owned(),
            );
        }
    }
    let mut generated = BTreeMap::new();
    for c in cases {
        let f = c.fields();
        assert!(
            generated
                .insert((f.family.as_str(), f.name.as_str()), outcome(c))
                .is_none()
        );
    }
    if generated == pinned {
        Ok(())
    } else {
        Err(format!(
            "generated {generated:?} differs from pin {pinned:?}"
        ))
    }
}

#[test]
fn registered_names_and_outcomes_match_the_tree_pin() {
    let pin = json::parse_unique(REGISTRY).unwrap();
    let registered: Vec<_> = DISPATCH.0.iter().map(|r| r.0).collect();
    compare(
        object(object(&pin).get("cases").unwrap()),
        &DISPATCH.cases(&source()).unwrap(),
        &registered,
    )
    .unwrap();
}

#[test]
fn the_pin_rejects_a_changed_outcome_a_missing_case_and_a_case_of_a_named_owner() {
    let mut f = CaseFields::new("cxT1");
    f.family = "capture".into();
    f.invariant = Some(String::new());
    f.temporal = Some("live".into());
    f.expected = Expected::Violation;
    let cases = [
        Case::try_from(f).unwrap(),
        forms::safety("capture").unwrap(),
        forms::typecheck("join").unwrap(),
    ];
    let names = ["cxT1-reachable", "capturex-new", "route-new", "typecheck"];
    assert_eq!(names.map(owner), ["capture", "session", "route", "session"]);
    let pin = r#"{"cxT1":{"outcome":"violation live"},"capture-safety":{"outcome":"ok safety"},"join-typecheck":{"outcome":"ok"},"capturex-new":{"outcome":"ok"},"route-new":{"outcome":"ok"}}"#;
    let check = |pin: &str, families: &[&str]| {
        let pin = json::parse_unique(pin).unwrap();
        compare(object(&pin), &cases, families)
    };
    let own = ["capture", "join"];
    check(pin, &own).unwrap();
    let outcome = pin.replace("violation live", "ok live");
    check(&outcome, &own).unwrap_err();
    let missing = pin.replace(r#""join-typecheck":{"outcome":"ok"},"#, "");
    check(&missing, &own).unwrap_err();
    check(pin, &["capture", "join", "route"]).unwrap_err();
    check(pin, &["capture", "join", "session"]).unwrap_err();
}
