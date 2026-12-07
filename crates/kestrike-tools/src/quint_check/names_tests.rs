//! Recorded identities determine family ownership before the pin's prefix rule applies.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

use super::dispatch::ORDER;
use super::*;
use crate::json::{self, Object, Value};
use crate::red_green::tree::blob_id;

pub(super) fn rows(member: &str) -> Vec<Value> {
    let blob = blob_id::<sha1::Sha1>(include_bytes!("../../../../quint/check.py"));
    recorded_tests::rows(include_str!("names_recorded.json"), &blob, member).unwrap()
}

pub(super) fn text(value: &Value) -> &str {
    let Value::String(s) = value else {
        panic!("expected text: {value:?}")
    };
    s.to_str().unwrap()
}
pub(super) fn object(value: &Value) -> &Object {
    let Value::Object(o) = value else {
        panic!("expected an object: {value:?}")
    };
    o
}
pub(super) fn array(value: &Value) -> &[Value] {
    let Value::Array(a) = value else {
        panic!("expected an array: {value:?}")
    };
    a
}

static NAMES: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    rows("names")
        .iter()
        .map(|v| {
            let [family, name] = array(v) else {
                panic!("expected family and name")
            };
            (text(family).into(), text(name).into())
        })
        .collect()
});

fn source() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

#[test]
fn module_order_and_registered_cases_follow_recorded_names() {
    let mut modules = Vec::new();
    let mut seen = BTreeSet::new();
    for (family, name) in &*NAMES {
        assert!(seen.insert(name), "duplicate recorded name {name}");
        let module = if family == "route" { "detect" } else { family };
        modules.push(module);
    }
    modules.dedup();
    assert_eq!(modules, ORDER.iter().map(|g| g[0]).collect::<Vec<_>>());
    let recorded: BTreeSet<_> = NAMES.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(
        ORDER
            .iter()
            .flat_map(|g| g.iter().copied())
            .collect::<Vec<_>>()
            .len(),
        recorded.len()
    );
    assert_eq!(
        ORDER
            .iter()
            .flat_map(|g| g.iter().copied())
            .collect::<BTreeSet<_>>(),
        recorded
    );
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
    mut log: impl Write,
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
            let mut prefixes = ORDER
                .iter()
                .flat_map(|g| g.iter().copied())
                .filter(|f| name.strip_prefix(f).is_some_and(|s| s.starts_with('-')));
            let family = prefixes.next().unwrap_or("session");
            assert!(prefixes.next().is_none(), "ambiguous family for {name}");
            writeln!(log, "{name}: {family}").unwrap();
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
        std::io::stderr(),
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
        forms::typecheck("join").unwrap(),
    ];
    let pin = r#"{"cxT1":{"outcome":"violation live"},"join-typecheck":{"outcome":"ok"},"capturex-new":{"outcome":"ok"},"route-new":{"outcome":"ok"}}"#;
    let check = |pin: &str, families: &[&str]| {
        let mut log = Vec::new();
        let result = compare(
            object(&json::parse_unique(pin).unwrap()),
            &cases,
            families,
            &mut log,
        );
        assert_eq!(log, b"capturex-new: session\nroute-new: route\n");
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
    assert!(check(pin, &["capture", "join", "route"]).is_err());
    assert!(check(pin, &["capture", "join", "session"]).is_err());
}
