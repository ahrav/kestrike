//! Recorded identities determine family ownership before the pin's prefix rule applies.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};
use std::sync::LazyLock;

use super::case_tests::{array, count, object, text, texts};
use super::dispatch::{ORDER, family_names};
use super::*;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

/// The digest covers the whole text of the names recording, its JSON whitespace included.
const NAMES_SHA256: &str = "300730b0502c8b0510520fb27e2d70b7fffcc2c5208a5b18d5e85dac0fc59824";

fn pinned(text: &str) -> Result<&str, String> {
    let whole = crate::python::hexdigest(text.as_bytes());
    if whole == NAMES_SHA256 {
        Ok(text)
    } else {
        Err(format!("the names recording changed: {whole}"))
    }
}

/// `rows` panics on a digest mismatch before parsing the recording.
pub(super) fn rows(member: &str) -> Vec<Value> {
    let text = pinned(include_str!("names_recorded.json")).unwrap();
    recorded_tests::rows(text, member).unwrap()
}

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

/// `recorded` preserves input order for items from families outside `born`.
pub(super) fn recorded<T>(items: Vec<T>, family: impl Fn(&T) -> &str) -> Vec<T> {
    let born = born();
    let listed = |item: &T| born.iter().any(|b| b.family == family(item));
    items.into_iter().filter(|item| !listed(item)).collect()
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

static NAMES: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    let rows = rows("names");
    assert_eq!(
        rows.len(),
        2741,
        "recorded name count differs from the reviewed count"
    );
    let mut seen = BTreeSet::new();
    let mut names: Vec<(String, String)> = rows
        .iter()
        .map(|v| {
            let [family, name] = array(v) else {
                panic!("expected family and name")
            };
            let name = text(name);
            assert!(seen.insert(name), "duplicate recorded name {name}");
            (text(family).into(), name.into())
        })
        .collect();
    for case in &*ADDED {
        let name = case.name.as_str();
        assert!(
            seen.insert(name),
            "a recording or an earlier row holds {name}"
        );
        let at = names
            .iter()
            .position(|(_, recorded)| *recorded == case.after)
            .unwrap_or_else(|| panic!("{name} stands behind no listed case {}", case.after));
        assert_eq!(names[at].0, case.family, "{name}");
        names.insert(at + 1, (case.family.clone(), case.name.clone()));
    }
    names
});

fn source() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

/// Appending a newline preserves the parsed rows but changes the digest.
#[test]
fn a_changed_names_recording_is_refused_ahead_of_its_rows() {
    let text = include_str!("names_recorded.json");
    assert_eq!(pinned(text), Ok(text));
    let changed = format!("{text}\n");
    let same = recorded_tests::rows(&changed, "names").unwrap();
    assert_eq!(same, recorded_tests::rows(text, "names").unwrap());
    let refusal = pinned(&changed).unwrap_err();
    assert!(
        refusal.starts_with("the names recording changed: "),
        "{refusal}"
    );
}

#[test]
fn module_order_and_registered_cases_follow_recorded_names() {
    let mut modules = Vec::new();
    for (family, _) in &*NAMES {
        let module = if family == "route" { "detect" } else { family };
        modules.push(module);
    }
    modules.dedup();
    let born = born();
    let listed = |family: &str| born.iter().any(|b| b.family == family);
    let order = ORDER.iter().map(|g| g[0]).filter(|module| !listed(module));
    assert_eq!(modules, order.collect::<Vec<_>>());
    let recorded: BTreeSet<_> = NAMES.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(recorded.len(), 45);
    let mut wanted: Vec<_> = recorded.iter().copied().collect();
    wanted.extend(born.iter().map(|b| b.family.as_str()));
    wanted.sort_unstable();
    assert!(
        wanted.windows(2).all(|pair| pair[0] < pair[1]),
        "{wanted:?}"
    );
    let tables = [
        ("DISPATCH", DISPATCH.0.iter().map(|r| r.0).collect()),
        ("ORDER", family_names().collect()),
        ("RUN_TABLE", RUN_TABLE.to_vec()),
    ];
    for (table, mut names) in tables as [(&str, Vec<&str>); 3] {
        names.sort_unstable();
        assert_eq!(names, wanted, "{table}");
    }
    assert!(DISPATCH.0.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let generated = DISPATCH.cases(&source()).unwrap();
    for family in &born {
        let own = generated.iter().map(Case::fields);
        let own = own.filter(|f| f.family == family.family).count();
        assert!(own > 0 && own == family.cases, "{}: {own}", family.family);
    }
    let generated = self::recorded(generated, |case| &case.fields().family);
    assert_eq!(
        generated
            .iter()
            .map(|c| (c.fields().family.clone(), c.fields().name.clone()))
            .collect::<Vec<_>>(),
        *NAMES
    );
    for case in &*ADDED {
        let at = NAMES.iter().position(|(_, name)| *name == case.name);
        let ahead = at.and_then(|at| at.checked_sub(1)).map(|at| &NAMES[at].1);
        assert_eq!(ahead, Some(&case.after), "{}", case.name);
    }
}

#[test]
fn the_registry_and_the_models_on_disk_hold_each_listed_count_and_file() {
    let pin =
        json::parse_unique(include_str!("../../../../verification/quint/expected.json")).unwrap();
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

fn compare(
    pin: &Object,
    cases: &[Case],
    registered: &[&str],
    say: &dyn Fn(&str),
) -> Result<(), String> {
    let owners: BTreeMap<_, _> = NAMES
        .iter()
        .map(|(f, n)| (n.as_str(), f.as_str()))
        .collect();
    let mut pinned = BTreeMap::new();
    for (key, v) in pin.iter() {
        let name = key.to_str().unwrap();
        let family = if let Some(&family) = owners.get(name) {
            family
        } else {
            let mut prefixes =
                family_names().filter(|f| name.strip_prefix(f).is_some_and(|s| s.starts_with('-')));
            let family = prefixes.next().unwrap_or("session");
            assert!(prefixes.next().is_none(), "ambiguous family for {name}");
            say(&format!("{name}: {family}"));
            family
        };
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
    let pin =
        json::parse_unique(include_str!("../../../../verification/quint/expected.json")).unwrap();
    let registered: Vec<_> = DISPATCH.0.iter().map(|r| r.0).collect();
    compare(
        object(object(&pin).get("cases").unwrap()),
        &DISPATCH.cases(&source()).unwrap(),
        &registered,
        &recorded_tests::noticed,
    )
    .unwrap();
}

#[test]
fn the_pin_rejects_a_changed_outcome_and_reports_inferred_owners() {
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
    let pin = r#"{"cxT1":{"outcome":"violation live"},"capture-safety":{"outcome":"ok safety"},"join-typecheck":{"outcome":"ok"},"capturex-new":{"outcome":"ok"},"route-new":{"outcome":"ok"}}"#;
    let check = |pin: &str, families: &[&str]| {
        let log = RefCell::new(Vec::new());
        let result = compare(
            object(&json::parse_unique(pin).unwrap()),
            &cases,
            families,
            &|line| log.borrow_mut().push(line.to_owned()),
        );
        assert_eq!(
            log.into_inner(),
            ["capturex-new: session", "route-new: route"]
        );
        result
    };
    check(pin, &["capture", "join"]).unwrap();
    assert!(
        check(
            &pin.replace("violation live", "ok live"),
            &["capture", "join"]
        )
        .is_err()
    );
    assert!(
        check(
            &pin.replace(r#""join-typecheck":{"outcome":"ok"},"#, ""),
            &["capture", "join"]
        )
        .is_err()
    );
    assert!(check(pin, &["capture", "join", "route"]).is_err());
    assert!(check(pin, &["capture", "join", "session"]).is_err());
}
