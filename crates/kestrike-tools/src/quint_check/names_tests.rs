//! Recorded identities determine family ownership before the pin's prefix rule applies.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use super::case_tests::{array, object, text};
use super::dispatch::{ORDER, family_names};
use super::*;
use crate::json::{self, Object, Value};

pub(super) fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(include_str!("names_recorded.json"), member).unwrap()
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
        2723,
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

#[test]
fn module_order_and_registered_cases_follow_recorded_names() {
    let mut modules = Vec::new();
    for (family, _) in &*NAMES {
        let module = if family == "route" { "detect" } else { family };
        modules.push(module);
    }
    modules.dedup();
    assert_eq!(modules, ORDER.iter().map(|g| g[0]).collect::<Vec<_>>());
    let recorded: BTreeSet<_> = NAMES.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(family_names().count(), recorded.len());
    assert_eq!(family_names().collect::<BTreeSet<_>>(), recorded);
    let registered: BTreeSet<_> = DISPATCH.0.iter().map(|r| r.0).collect();
    assert!(registered.is_subset(&recorded));
    assert!(DISPATCH.0.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let expected: Vec<_> = NAMES
        .iter()
        .filter(|(f, _)| registered.contains(f.as_str()))
        .cloned()
        .collect();
    let generated = DISPATCH.cases(&source()).unwrap();
    assert_eq!(
        generated
            .iter()
            .map(|c| (c.fields().family.clone(), c.fields().name.clone()))
            .collect::<Vec<_>>(),
        expected
    );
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
