use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::json;
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::record_support::{CONTEXT, admitted_rows, edited, edited_documents};

const ROWS: &str = include_str!("gamedays_recorded.json");

static ROWS_FILE: LazyLock<Object> =
    LazyLock::new(|| admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn head() -> &'static Object {
    members(
        ROWS_FILE
            .get("recorded")
            .expect("the rows name their recording"),
    )
}

fn rows() -> &'static [Value] {
    items(ROWS_FILE.get("rows").expect("the rows file holds its rows"))
}

fn row(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

fn of_case(case: &str) -> Vec<&'static Value> {
    let found: Vec<_> = rows()
        .iter()
        .filter(
            |row| matches!(members(row).get("case"), Some(Value::String(named)) if *named == case),
        )
        .collect();
    assert!(!found.is_empty(), "the rows hold the case {case}");
    found
}

fn function(row: &Value) -> String {
    string(
        members(row)
            .get("function")
            .expect("a row names its function"),
    )
    .to_string()
}

fn differs(row: &Value) -> Option<String> {
    members(row)
        .get("differs")
        .map(|differs| string(differs).to_string())
}

fn expected(row: &Value) -> &Object {
    members(
        members(row)
            .get("expected")
            .expect("a row records its result"),
    )
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn inputs(row: &Value) -> (Object, Context, BTreeSet<Text>) {
    let (record, mut ctx) = edited(row, top());
    let fields = members(row);
    if let Some(steps) = fields.get("fis") {
        apply(&mut ctx.fis, steps);
    }
    let deep = fields.get("deep").map(members);
    let deep_in = |part: &str| deep.filter(|deep| deep.get(part).is_some());
    let of_packages = deep_in("packages");
    let of_catalog = deep_in("gamedays");
    if let Some(deep) = deep.filter(|_| of_packages.is_none() && of_catalog.is_none()) {
        deepen(&mut ctx.fis, deep);
    }
    if let Some(steps) = fields.get("gamedays") {
        let mut catalog = ctx.gamedays.take().unwrap_or(Value::Null);
        apply(&mut catalog, steps);
        ctx.gamedays = (!matches!(catalog, Value::Null)).then_some(catalog);
    }
    if let (Some(deep), Some(catalog)) = (of_catalog, ctx.gamedays.as_mut()) {
        deepen(catalog, deep);
    }
    let runbooks: BTreeSet<Text> = fields
        .get("runbook_ids")
        .map(|ids| items(ids).iter().map(string).cloned().collect())
        .unwrap_or_default();
    ctx.packages = match fields.get("packages") {
        None | Some(Value::Null) => None,
        Some(Value::String(mode)) => {
            assert!(
                *mode == "entries",
                "{} reads the packages {mode}",
                name(row)
            );
            let found = check_gameday_catalog(&ctx, &runbooks, &owners(row));
            let catalog = entries(ctx.gamedays.as_ref().expect("a catalog"));
            assert_eq!(
                found,
                Ok(Some(catalog.clone())),
                "{} admits its catalog",
                name(row)
            );
            Some(catalog)
        }
        Some(steps) => {
            let mut packages = Value::Object(crate::readiness::record_support::packages());
            apply(&mut packages, steps);
            if let Some(deep) = of_packages {
                deepen(&mut packages, deep);
            }
            Some(members(&packages).clone())
        }
    };
    (record, ctx, runbooks)
}

fn owners(row: &Value) -> Vec<(&str, &str)> {
    let Some(table) = members(row).get("owners") else {
        return GAMEDAY_JUDGES.to_vec();
    };
    (members(table).iter())
        .map(|(package, judge)| {
            let package = package.to_str().expect("a package id of UTF-8");
            (package, string(judge).to_str().expect("a judge of UTF-8"))
        })
        .collect()
}

fn nested(depth: u64, leaf: Option<&Value>) -> Value {
    let (inner, wraps) = match leaf {
        Some(leaf) if !matches!(leaf, Value::Null) => (leaf.clone(), depth),
        _ => (Value::Array(Vec::new()), depth.saturating_sub(1)),
    };
    (0..wraps).fold(inner, |inner, _| Value::Array(vec![inner]))
}

fn deepen(value: &mut Value, deep: &Object) {
    let depth = match deep.get("depth") {
        Some(Value::Integer(depth)) => depth.to_string().parse().expect("a depth of 64 bits"),
        other => panic!("a depth, not {other:?}"),
    };
    apply(
        value,
        &Value::Array(vec![Value::Array(vec![
            text("set"),
            deep.get("path").expect("a path").clone(),
            nested(depth, deep.get("leaf")),
        ])]),
    );
}

fn entries(catalog: &Value) -> Object {
    let mut by_id = Object::new();
    for entry in items(
        members(catalog)
            .get("entries")
            .expect("the catalog's entries"),
    ) {
        let id = string(members(entry).get("id").expect("an entry's id"));
        by_id.insert(id.clone(), entry.clone());
    }
    by_id
}

/// `outcome` calls the row's function on its inputs and writes a return as the recorder does: the
/// manifest that [`check_fis`] returns as `fis`, the catalog's entries by id as `entries`, a digest as
/// its text, and the two objects of [`check_gamedays`] as a pair.
fn outcome(row: &Value) -> Result<Value, Refusal> {
    let (record, ctx, runbooks) = inputs(row);
    match function(row).as_str() {
        "check_fis" => check_fis(&ctx).map(|fis| {
            assert!(
                std::ptr::eq(fis, &ctx.fis),
                "{} returns the manifest",
                name(row)
            );
            text("fis")
        }),
        "check_gameday_catalog" => {
            check_gameday_catalog(&ctx, &runbooks, &owners(row)).map(|found| match found {
                None => Value::Null,
                Some(found) => {
                    let catalog = ctx.gamedays.as_ref().expect("an admitted catalog");
                    assert_eq!(
                        found,
                        entries(catalog),
                        "{} returns the entries by id",
                        name(row)
                    );
                    text("entries")
                }
            })
        }
        "package_digest" => {
            let catalog = members(ctx.gamedays.as_ref().expect("a catalog"));
            let named = string(members(row).get("entry").expect("the entry a row names"));
            let found = entries(&Value::Object(catalog.clone()));
            let entry = members(found.get_text(named).expect("the named entry"));
            let budgets = members(catalog.get("budgets").expect("the budgets"));
            let rule = catalog.get("run_rule").expect("the run rule");
            gameday::package_digest(entry, rule, budgets, &ctx.fis)
                .map(|digest| text(&digest))
                .map_err(|unfound| Refusal::fault(Text::from(unfound.to_string())))
        }
        "check_gamedays" => check_gamedays(&record, &ctx).map(|(judged, reasons)| {
            Value::Array(vec![Value::Object(judged), Value::Object(reasons)])
        }),
        other => panic!("a row calls {other}"),
    }
}

fn base_value() -> &'static Value {
    expected(row("the base context"))
        .get("value")
        .expect("the base context records its whole value")
}

/// `recorded_value` returns a row's recorded value, or the value of the base context with the row's
/// recorded packages and reasons in place of the base's.
fn recorded_value(row: &Value) -> Option<Value> {
    let expected = expected(row);
    if let Some(value) = expected.get("value") {
        return Some(value.clone());
    }
    let against = expected.get("against")?;
    assert_eq!(*string(against), "the base context", "{}", name(row));
    let [Value::Object(mut judged), Value::Object(mut reasons)] =
        <[Value; 2]>::try_from(items(base_value()).to_vec()).expect("a pair")
    else {
        panic!("the base value is a pair of objects");
    };
    for (part, changed) in [(&mut judged, "packages"), (&mut reasons, "reasons")] {
        for (key, value) in members(expected.get(changed).expect("the changed members")).iter() {
            assert!(
                part.get_text(key).is_some(),
                "{} changes a member the base holds",
                name(row)
            );
            part.insert(key.clone(), value.clone());
        }
    }
    Some(Value::Array(vec![
        Value::Object(judged),
        Value::Object(reasons),
    ]))
}

/// `recorded_once` returns `true` when `expected` records exactly one script outcome: a value, a
/// refusal's sentence, the class of a fault, or the packages and reasons that differ from the base
/// context.
fn recorded_once(expected: &Object) -> bool {
    let named =
        |key: &str| matches!(expected.get(key), Some(Value::String(text)) if !text.is_empty());
    let held: Vec<&str> = ["value", "refusal", "fault", "against"]
        .into_iter()
        .filter(|key| expected.get(key).is_some())
        .collect();
    match held.as_slice() {
        ["value"] => expected.len() == 1,
        [key @ ("refusal" | "fault")] => expected.len() == 1 && named(key),
        ["against"] => {
            expected.len() == 3
                && named("against")
                && matches!(expected.get("packages"), Some(Value::Object(_)))
                && matches!(expected.get("reasons"), Some(Value::Object(_)))
        }
        _ => false,
    }
}

/// A row whose `differs` is `fault` is a fault of the library over a recorded value or refusal of the
/// script. When `differs` is `sentence`, the library refuses with the row's `library` sentence, which
/// differs from the recorded refusal. Otherwise a recorded `refusal` is a refusal of the same
/// sentence, a recorded `fault` of any class a fault, and a recorded value the same value.
fn assert_outcome(row: &Value) {
    let name = name(row);
    let found = outcome(row);
    let expected = expected(row);
    assert!(recorded_once(expected), "{name} records one outcome");
    if let Some(differs) = members(row).get("differs") {
        let refusal = found.expect_err("a row that differs is no value of the library");
        let (kind, recorded) = match string(differs).to_string().as_str() {
            "fault" => (Kind::Fault, expected.get("fault").is_none()),
            "sentence" => (
                Kind::Refused,
                expected
                    .get("refusal")
                    .is_some_and(|sentence| *string(sentence) != *refusal.sentence()),
            ),
            other => panic!("{name} differs as {other}"),
        };
        assert_eq!(refusal.kind(), kind, "{name}: {refusal}");
        assert!(recorded, "{name} records the script's answer");
        if expected.get("against").is_some() {
            assert!(recorded_value(row).is_some(), "{name}");
        }
        if kind == Kind::Refused {
            let library = members(row).get("library").map(string);
            assert_eq!(Some(refusal.sentence()), library, "{name}");
        }
        return;
    }
    match (expected.get("refusal"), expected.get("fault"), &found) {
        (Some(Value::String(sentence)), None, Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            assert_eq!(refusal.sentence(), sentence, "{name}");
        }
        (None, Some(Value::String(_)), Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (None, None, Ok(value)) => {
            assert_eq!(Some(value), recorded_value(row).as_ref(), "{name}");
        }
        (_, _, found) => panic!("{name}: {found:?} against the recorded {expected:?}"),
    }
}

#[test]
fn each_row_gives_the_recorded_outcome() {
    for row in rows() {
        assert_outcome(row);
    }
}

#[test]
fn the_rows_name_the_recorded_context_and_the_count_of_each_function() {
    let head = head();
    assert_eq!(head.get("context"), Some(&text("context_recorded.json")));
    assert_eq!(head.get("python"), Some(&text("3.9.25")));
    assert_eq!(
        head.get("commit"),
        Some(&text("fb5eb21674ef48188a8ad726825696081420d71c"))
    );
    assert!(admitted_rows(&ROWS.replacen("88bddf3d", "88bddf30", 1), CONTEXT).is_err());
    let counts = [
        ("check_fis", 18),
        ("check_gameday_catalog", 201),
        ("check_gamedays", 245),
        ("package_digest", 1),
    ];
    for (named, count) in counts {
        let found = rows().iter().filter(|row| function(row) == named).count();
        assert_eq!(found, count, "{named}");
    }
    assert_eq!(
        rows().len(),
        counts.iter().map(|(_, count)| count).sum::<usize>()
    );
}

#[test]
fn the_owning_judges_are_the_recorded_pair() {
    let recorded = members(head().get("judges").expect("the recorded judges"));
    let judges: Vec<(String, Value)> = recorded
        .iter()
        .map(|(key, judge)| (key.to_string(), judge.clone()))
        .collect();
    let fixed: Vec<(String, Value)> = GAMEDAY_JUDGES
        .iter()
        .map(|(package, judge)| (package.to_string(), text(judge)))
        .collect();
    assert_eq!(judges, fixed);
}

/// The row's inputs as one value: the record, the pinned files, the manifest, the catalog, the packages
/// the row reads, the runbook ids and the table of owning judges. Packages read from the catalog stand
/// as the recorded packages, so an edit of the catalog counts once. Packages a row edits stand as
/// edited, so each edited member of a package counts, and a change in the order of the recorded
/// packages counts once.
fn input_value(row: &Value) -> Value {
    let [record, context] = edited_documents(row);
    let (_, ctx, runbooks) = inputs(row);
    let selector = members(row).get("packages");
    let recorded = crate::readiness::record_support::packages();
    let edited = match selector {
        Some(Value::Array(_)) => ctx.packages,
        _ => None,
    };
    let ordered = edited.as_ref().is_none_or(|held| {
        let kept = (held.iter().map(|(id, _)| id)).filter(|id| recorded.get_text(id).is_some());
        let fixed = (recorded.iter().map(|(id, _)| id)).filter(|id| held.get_text(id).is_some());
        kept.eq(fixed)
    });
    let packages = match (selector, edited) {
        (None | Some(Value::Null), _) => Value::Null,
        (_, Some(held)) => Value::Object(held),
        (_, None) => Value::Object(recorded),
    };
    let mut table = Object::new();
    for (package, judge) in owners(row) {
        table.insert(package, text(judge));
    }
    Value::Array(vec![
        record,
        members(&context).get("files").expect("the files").clone(),
        ctx.fis,
        ctx.gamedays.unwrap_or(Value::Null),
        packages,
        Value::Bool(ordered),
        Value::Array(runbooks.into_iter().map(Value::String).collect()),
        Value::Object(table),
    ])
}

fn differences(left: &Value, right: &Value) -> usize {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            let changed: usize = left
                .iter()
                .map(|(key, member)| {
                    right
                        .get_text(key)
                        .map_or(1, |other| differences(member, other))
                })
                .sum();
            changed
                + right
                    .iter()
                    .filter(|(key, _)| left.get_text(key).is_none())
                    .count()
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => left
            .iter()
            .zip(right)
            .map(|(left, right)| differences(left, right))
            .sum(),
        (Value::String(left), Value::String(right)) if left == right => 0,
        (left, right) => usize::from(json::dump(left) != json::dump(right)),
    }
}

#[test]
fn each_refusal_or_fault_differs_from_its_passing_control_in_one_member() {
    let mut controlled = 0;
    let mut passed = BTreeSet::new();
    for row in rows() {
        let Some(control) = members(row).get("control") else {
            continue;
        };
        let control = self::row(&string(control).to_string());
        assert!(outcome(row).is_err(), "{} fails", name(row));
        if passed.insert(name(control).to_string()) {
            assert!(outcome(control).is_ok(), "{} passes", name(control));
        }
        assert_eq!(
            differences(&input_value(row), &input_value(control)),
            1,
            "{} differs from {} in one member",
            name(row),
            name(control)
        );
        controlled += 1;
    }
    assert_eq!(controlled, 305);
}

fn carried(case: &str, count: usize) -> Vec<&'static Value> {
    let rows = of_case(case);
    assert_eq!(rows.len(), count, "{case}");
    for row in &rows {
        assert_outcome(row);
    }
    rows
}

fn judged_by(named: &str) -> (Object, Object) {
    let found = outcome(row(named)).unwrap_or_else(|why| panic!("{named} passes: {why}"));
    match <[Value; 2]>::try_from(items(&found).to_vec()) {
        Ok([Value::Object(judged), Value::Object(reasons)]) => (judged, reasons),
        other => panic!("{named} returns two objects, not {other:?}"),
    }
}

fn package<'a>(judged: &'a Object, name: &str) -> &'a Object {
    members(
        judged
            .get(name)
            .unwrap_or_else(|| panic!("the result holds {name}")),
    )
}

fn blocked(judged: &Object, name: &str) -> Vec<String> {
    texts_of(
        package(judged, name)
            .get("blocked")
            .expect("the blocking reasons"),
    )
}

fn texts_of(value: &Value) -> Vec<String> {
    items(value)
        .iter()
        .map(|item| string(item).to_string())
        .collect()
}

fn catalog() -> Object {
    let ctx = crate::readiness::record_support::context(top());
    members(ctx.gamedays.as_ref().expect("the recorded catalog")).clone()
}

fn entry(catalog: &Object, name: &str) -> Object {
    members(
        entries(&Value::Object(catalog.clone()))
            .get(name)
            .expect("the entry"),
    )
    .clone()
}

fn recorded_item(name: &str) -> Object {
    let record = crate::readiness::record_support::record();
    let found = items(record.get("items").expect("the items"))
        .iter()
        .find(|item| members(item).get("id") == Some(&text(name)))
        .unwrap_or_else(|| panic!("the record holds {name}"));
    members(found).clone()
}

#[test]
fn a_package_names_runbooks_the_index_holds() {
    carried("a_package_names_runbooks_the_index_holds", 4);
    let (listed, _) = judged_by("GD-8 lists a runbook the index holds, judged");
    assert!(listed.get("GD-8").is_some());
    assert!(blocked(&listed, "GD-11").contains(&"it names no runbook to walk".to_string()));
    let (both, _) = judged_by("GD-8 and GD-11 list a runbook the index holds, judged");
    assert!(!blocked(&both, "GD-11").contains(&"it names no runbook to walk".to_string()));
}

#[test]
fn the_committed_catalog_holds_gd_1_to_gd_14_each_with_mode_oracle_guardrail_and_restoration() {
    carried(
        "the_committed_catalog_holds_gd_1_to_gd_14_each_with_mode_oracle_guardrail_and_restoration",
        1,
    );
    let catalog = catalog();
    let entries = entries(&Value::Object(catalog.clone()));
    let ids: Vec<String> = entries.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(ids, (1..=14).map(|n| format!("GD-{n}")).collect::<Vec<_>>());
    let modes: Vec<String> = entries
        .iter()
        .map(|(_, entry)| string(members(entry).get("mode").expect("a mode")).to_string())
        .collect();
    let causal = |n| vec!["causal"; n];
    let written = [vec!["rehearsal"], causal(3), vec!["rehearsal"], causal(5)]
        .concat()
        .into_iter()
        .chain(["tabletop", "rehearsal", "rehearsal", "rehearsal"])
        .collect::<Vec<_>>();
    assert_eq!(modes, written);
    assert_eq!(
        HOST_STOPS,
        [
            "GD-2", "GD-3", "GD-4", "GD-5", "GD-7", "GD-10", "GD-12", "GD-13"
        ]
    );
    for (id, entry) in entries.iter() {
        let entry = members(entry);
        let oracle = members(entry.get("oracle").expect("an oracle"));
        assert!(filled(oracle.get("reach").expect("a reach")), "{id}");
        assert!(filled(oracle.get("expected").expect("an outcome")), "{id}");
        assert!(
            !items(entry.get("guardrail").expect("guardrails")).is_empty(),
            "{id}"
        );
        let restoration = members(entry.get("restoration").expect("a restoration"));
        let class = string(restoration.get("class").expect("a class"));
        assert!(RESTORATIONS.iter().any(|kind| *class == *kind), "{id}");
        if HOST_STOPS.iter().any(|stop| *id == *stop) {
            let guards = texts_of(entry.get("guardrail").expect("guardrails"));
            assert!(
                HOST_GUARD
                    .iter()
                    .all(|guard| guards.contains(&guard.to_string())),
                "{id}"
            );
            assert!(*class != "automatic", "{id}");
        }
        let graded: BTreeSet<String> = items(entry.get("hypothesis").expect("clauses"))
            .iter()
            .flat_map(|clause| texts_of(members(clause).get("items").expect("items")))
            .collect();
        let held: BTreeSet<String> = texts_of(entry.get("items").expect("items"))
            .into_iter()
            .collect();
        assert_eq!(graded, held, "{id}");
        let marked = texts_of(entry.get("prerequisites").expect("prerequisites"));
        assert!(
            marked.iter().any(|prerequisite| prerequisite.contains(TBD)),
            "{id}"
        );
    }
    let injection = members(
        entry(&catalog, "GD-8")
            .get("injection")
            .expect("an injection"),
    )
    .clone();
    assert_eq!(injection.get("profile"), Some(&text("fis-pause")));
    assert!(filled(catalog.get("run_rule").expect("a run rule")));
    let budgets = members(catalog.get("budgets").expect("budgets"));
    let units: Vec<(String, Value)> = budgets
        .iter()
        .map(|(key, budget)| {
            (
                key.to_string(),
                members(budget).get("unit").expect("a unit").clone(),
            )
        })
        .collect();
    let fixed: Vec<(String, Value)> = BUDGETS
        .iter()
        .map(|(key, unit)| (key.to_string(), text(unit)))
        .collect();
    assert_eq!(units, fixed);
    assert!(
        budgets
            .iter()
            .all(|(_, budget)| members(budget).get("value") == Some(&Value::Null))
    );
    let (judged, reasons) = judged_by("the base context");
    assert_eq!(
        package(&judged, "GD-11").get("kind"),
        Some(&text("rehearsal"))
    );
    assert_eq!(package(&judged, "GD-2").get("kind"), Some(&text("staging")));
    let judged_modes: Vec<String> = judged
        .iter()
        .map(|(_, found)| string(members(found).get("mode").expect("a mode")).to_string())
        .collect();
    assert_eq!(judged_modes, modes);
    assert!(ids.iter().all(|id| !blocked(&judged, id).is_empty()));
    let record = crate::readiness::record_support::record();
    for item in items(record.get("items").expect("the items")) {
        let item = members(item);
        if string(item.get("id").expect("an id"))
            .to_string()
            .ends_with("-staging-safety")
        {
            assert_eq!(item.get("floor"), Some(&text("safety")));
        }
    }
    let open = texts_of(reasons.get("gamedays").expect("the open packages"));
    assert!(
        open.contains(&"GD-1 is blocked: budget planned-handoff-dark-time is null".to_string())
    );
    let nulls: Vec<String> = BUDGETS
        .iter()
        .map(|(key, _)| format!("budget {key} is null"))
        .collect();
    assert_eq!(
        texts_of(reasons.get("budgets").expect("the open budgets")),
        nulls
    );
}

fn digests(judged: &Object) -> Vec<(String, Value)> {
    judged
        .iter()
        .map(|(name, found)| {
            (
                name.to_string(),
                members(found).get("digest").expect("a digest").clone(),
            )
        })
        .collect()
}

fn changed(named: &str) -> Vec<String> {
    let (base, _) = judged_by("the base context");
    let (edited, _) = judged_by(named);
    digests(&base)
        .into_iter()
        .zip(digests(&edited))
        .filter(|(left, right)| left != right)
        .map(|((name, _), _)| name)
        .collect()
}

fn canonical(members: Vec<(&str, Value)>) -> Value {
    let mut document = Object::new();
    for (key, member) in members {
        document.insert(key, member);
    }
    text(&crate::python::hexdigest(
        json::text_sorted(&Value::Object(document)).as_bytes(),
    ))
}

#[test]
fn each_package_digest_covers_its_entry_its_budgets_and_its_profile_only() {
    carried(
        "each_package_digest_covers_its_entry_its_budgets_and_its_profile_only",
        9,
    );
    let (judged, _) = judged_by("the base context, as its digests");
    let distinct: BTreeSet<String> = digests(&judged)
        .into_iter()
        .map(|(_, digest)| string(&digest).to_string())
        .collect();
    assert_eq!(distinct.len(), 14);
    let catalog = catalog();
    let ctx = crate::readiness::record_support::context(top());
    let fis = members(&ctx.fis);
    let rule = catalog.get("run_rule").expect("a run rule").clone();
    let budgets = members(catalog.get("budgets").expect("budgets"));
    let bound = |names: &[&str]| {
        let mut used = Object::new();
        for name in names {
            used.insert(*name, budgets.get(name).expect("a budget").clone());
        }
        Value::Object(used)
    };
    let without_judge = |name| Value::Object(entry(&catalog, name).without("judge"));
    let digest = |name: &str| {
        package(&judged, name)
            .get("digest")
            .expect("a digest")
            .clone()
    };
    let gd2 = canonical(vec![
        ("entry", without_judge("GD-2")),
        ("run_rule", rule.clone()),
        ("budgets", bound(&["origin-load", "re-enrollment-drain"])),
        ("profile", Value::Null),
    ]);
    assert_eq!(digest("GD-2"), gd2);
    let pause = members(fis.get("profiles").expect("profiles"))
        .get("fis-pause")
        .expect("fis-pause");
    let types = members(fis.get("eligible_types").expect("types"));
    let action = string(members(pause).get("action").expect("an action"));
    let mut profile = Object::new();
    profile.insert("row", pause.clone());
    profile.insert(
        "eligible_types",
        types.get_text(action).expect("the types").clone(),
    );
    for key in ["production_timeout_io_us", "bounds"] {
        profile.insert(key, fis.get(key).expect("a manifest field").clone());
    }
    let gd8 = canonical(vec![
        ("entry", without_judge("GD-8")),
        ("run_rule", rule),
        ("budgets", bound(&[])),
        ("profile", Value::Object(profile)),
    ]);
    assert_eq!(digest("GD-8"), gd8);
    assert_eq!(
        expected(row("GD-14 judged by a stand-in")).get("value"),
        Some(&digest("GD-14"))
    );
    assert_eq!(changed("GD-9 adds an abort"), ["GD-9"]);
    assert_eq!(changed("origin-load set to 50"), ["GD-2", "GD-5"]);
    assert_eq!(changed("another run rule").len(), 14);
    for named in [
        "fis-pause runs 90 seconds",
        "the pause action drops io2",
        "the production timeout is 1",
    ] {
        assert_eq!(changed(named), ["GD-8"], "{named}");
    }
    assert!(changed("fis-read-latency runs 90 seconds").is_empty());
}

#[test]
fn the_digest_reads_a_float_a_character_outside_ascii_and_a_lone_surrogate_and_faults_past_its_depth()
 {
    for (named, packages) in [
        ("origin-load set to 2.5", &["GD-2", "GD-5"][..]),
        (
            "GD-9's claim holds a character outside ASCII",
            &["GD-9"][..],
        ),
        ("GD-9's claim holds a lone surrogate", &["GD-9"][..]),
        ("fis-pause holds a member nested 900 deep", &["GD-8"][..]),
        ("fis-pause holds a member nested 985 deep", &["GD-8"][..]),
    ] {
        assert_outcome(row(named));
        assert_eq!(changed(named), packages, "{named}");
    }
    for named in [
        "fis-pause holds a member nested 986 deep",
        "fis-pause holds a member nested 995 deep",
    ] {
        assert_outcome(row(named));
        assert_eq!(
            expected(row(named)).get("fault"),
            Some(&text("RecursionError"))
        );
        let refusal = outcome(row(named)).expect_err("a fault");
        assert_eq!(
            *refusal.sentence(),
            "the digest document of GD-8 nests deeper than 988 levels"
        );
    }
}

fn refuses(row: &Value, words: &str) {
    let refusal = outcome(row).expect_err("the row is refused");
    assert!(
        refusal.sentence().to_string().contains(words),
        "{}: {refusal}",
        name(row)
    );
}

#[test]
fn a_package_grades_exactly_the_items_citing_it() {
    let rows = carried("a_package_grades_exactly_the_items_citing_it", 4);
    refuses(rows[0], "package GD-9 grades no item");
    refuses(
        rows[1],
        "package GD-9 grades ['census-full-staging'], but the items citing it are []",
    );
    refuses(rows[2], "GD-9 hypothesis is no clause list");
    refuses(
        rows[3],
        "package GD-9 grades ['census-full-staging'], but the items citing it are \
         ['census-full-staging', 'census-full-staging-again']",
    );
}

#[test]
fn a_package_and_the_classes_it_grades_name_each_other() {
    let rows = carried("a_package_and_the_classes_it_grades_name_each_other", 6);
    let words = [
        "class census-full cites gameday:GD-2, which grades items of ['host-loss-multi-shard'] only",
        "class census-full holds items GD-9 grades and cites it under no staging cell",
        "class reconciler-stop holds items GD-7 grades and cites it under no staging cell",
        "GD-9 names class store-outage, but its items grade the classes ['census-full']",
        "GD-9 names class None, but its items grade the classes ['census-full']",
        "GD-14 names class census-full, but its items grade the classes []",
    ];
    assert_eq!(rows.len(), words.len());
    for (row, words) in rows.into_iter().zip(words) {
        refuses(row, words);
    }
}

#[test]
fn a_tabletop_result_never_grades_a_staging_or_floor_item() {
    let rows = carried("a_tabletop_result_never_grades_a_staging_or_floor_item", 2);
    let record = crate::readiness::record_support::record();
    let classes = members(record.get("classes").expect("classes"));
    let evidence = members(classes.get("unknown-write").expect("unknown-write"))
        .get("evidence")
        .expect("evidence");
    assert_eq!(
        json::dump(evidence),
        "{\"rehearsal\":[\"gameday:GD-11\"]}\n"
    );
    for row in rows {
        refuses(row, "GD-11 is a tabletop and grades a floor item");
    }
}

#[test]
fn a_tabletop_injects_no_fault_and_changes_no_state() {
    let rows = carried("a_tabletop_injects_no_fault_and_changes_no_state", 5);
    refuses(rows[0], "GD-11 injection is no action with a null profile");
    refuses(rows[1], "GD-11 is a tabletop, which injects no fault");
    refuses(rows[2], "GD-11 is a tabletop, which injects no fault");
    refuses(rows[3], "GD-11 mode is not tabletop");
    refuses(
        rows[4],
        "GD-11 binds the budgets [('alarm-delivery-time', 'unknown-write-tabletop')]",
    );
}

#[test]
fn a_committed_package_whose_restoration_stops_actuation_names_the_restarts_approvals() {
    carried(
        "a_committed_package_whose_restoration_stops_actuation_names_the_restarts_approvals",
        1,
    );
    let restart = format!(
        "the effect class and the approvals of RB-control-plane step 3 for a reconciler that \
         actuates: {TBD}"
    );
    let catalog = catalog();
    let all = entries(&Value::Object(catalog.clone()));
    let steps = |entry: &Value| {
        let restoration = members(members(entry).get("restoration").expect("a restoration"));
        string(restoration.get("steps").expect("steps")).to_string()
    };
    let prerequisites =
        |entry: &Value| texts_of(members(entry).get("prerequisites").expect("a list"));
    let stopping: Vec<String> = all
        .iter()
        .filter(|(_, entry)| steps(entry).contains("stops the reconciler's actuation"))
        .map(|(id, _)| id.to_string())
        .collect();
    let named = [
        "GD-1", "GD-2", "GD-3", "GD-4", "GD-5", "GD-7", "GD-8", "GD-10", "GD-12", "GD-13",
    ];
    assert_eq!(stopping, named);
    let approving: Vec<String> = all
        .iter()
        .filter(|(_, entry)| prerequisites(entry).contains(&restart))
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(approving, stopping);
    for (id, entry) in all.iter() {
        if stopping.contains(&id.to_string()) && *id != "GD-7" {
            assert_eq!(prerequisites(entry).last(), Some(&restart), "{id}");
        }
    }
    let (judged, _) = judged_by("GD-8 waits on the restart's approvals alone");
    assert_eq!(blocked(&judged, "GD-8"), [restart]);
}

#[test]
fn a_package_that_stops_or_restarts_hosts_carries_the_volume_guardrails_and_a_manual_restoration() {
    let rows = carried(
        "a_package_that_stops_or_restarts_hosts_carries_the_volume_guardrails_and_a_manual_restoration",
        26,
    );
    for (stop, rows) in HOST_STOPS.iter().zip(rows.chunks(3)) {
        for row in &rows[..2] {
            refuses(
                row,
                &format!(
                    "{stop} stops or restarts hosts, a partition or an AZ without the abort guardrails"
                ),
            );
        }
        refuses(
            rows[2],
            &format!("{stop} stops or restarts hosts, which stay down until an operator step"),
        );
    }
    let (judged, _) = judged_by("GD-4 holds the two guardrails alone, judged");
    assert!(judged.get("GD-4").is_some());
}

#[test]
fn a_package_names_the_owning_judge_the_grader_reruns_or_none() {
    let rows = carried(
        "a_package_names_the_owning_judge_the_grader_reruns_or_none",
        6,
    );
    let judged: Vec<(String, Value)> = entries(&Value::Object(catalog()))
        .iter()
        .filter_map(|(id, entry)| match members(entry).get("judge") {
            Some(Value::Null) | None => None,
            Some(judge) => Some((id.to_string(), judge.clone())),
        })
        .collect();
    assert_eq!(judged, [("GD-2".to_string(), text("gameday-judge"))]);
    for row in &rows[..5] {
        let package = &name(row)[..name(row).find(' ').expect("a package")];
        let owner = if package == "GD-2" {
            "'gameday-judge'"
        } else {
            "None"
        };
        refuses(
            row,
            &format!(
                "{package} judge is not {owner}, the owning judge GAMEDAY_JUDGES fixes: a package \
                 names its owning judge by the receipt's key, that of the judge `judge` reruns over \
                 its records, or null when none does"
            ),
        );
    }
    refuses(rows[5], "entries are not");
}

#[test]
fn a_package_off_its_shape_is_refused() {
    let rows = carried("a_package_off_its_shape_is_refused", 47);
    let words = [
        ("blank reach", "names no reach of its intended fault"),
        ("blank expected", "and no expected outcome"),
        ("oracle key", "and no expected outcome"),
        ("mode type", "GD-9 mode is not causal"),
        ("mode", "GD-9 mode is not causal"),
        ("foreign item", "hypothesis is no clause list"),
        ("empty items", "hypothesis is no clause list"),
        ("blank clause", "hypothesis is no clause list"),
        ("clause key", "hypothesis is no clause list"),
        ("unknown bound", "hypothesis is no clause list"),
        ("bound type", "hypothesis is no clause list"),
        ("no clause", "hypothesis is no clause list"),
        ("no guardrail", "names no abort guardrail"),
        ("blank guardrail", "names no abort guardrail"),
        ("one blank guardrail", "names no abort guardrail"),
        ("one blank not_claimed", "GD-9 claim and not_claimed"),
        ("one blank item", "package GD-9 grades no item"),
        ("injection key", "injection is no action"),
        ("restoration key", "restoration is no class"),
        ("restoration class", "restoration is no class"),
        ("blank steps", "restoration is no class"),
        ("blank action", "injection is no action"),
        ("runbook", "names a runbook the index lacks"),
        ("runbooks type", "names a runbook the index lacks"),
        ("class type", "GD-9 class is neither null nor a text"),
        ("blank claim", "GD-9 claim and not_claimed"),
        ("no not_claimed", "GD-9 claim and not_claimed"),
        ("blank not_claimed", "GD-9 claim and not_claimed"),
        ("prerequisites type", "GD-9 prerequisites"),
        ("blank prerequisite", "GD-9 prerequisites"),
        ("no prerequisite", "GD-9 prerequisites"),
        ("prerequisite deleted", "GD-9 prerequisites"),
        ("prerequisite added", "GD-9 prerequisites"),
        ("prerequisite repeated", "GD-9 prerequisites"),
        ("entry key", "entries are not"),
        ("unknown class", "GD-9 names class no-class"),
    ];
    assert_eq!(words.len(), 36);
    for (row, (label, words)) in rows.iter().zip(words) {
        assert_eq!(name(row), format!("GD-9 {label}"));
        refuses(row, words);
    }
    refuses(rows[36], "entries are not");
    let shapes = [
        ("budgets", "budgets are not"),
        ("budget", "budgets are not"),
        ("entries", "entries are not"),
        ("entry", "entries are not"),
        ("hypothesis", "hypothesis is no clause list"),
        ("clause", "hypothesis is no clause list"),
        ("bound", "hypothesis is no clause list"),
        ("injection", "injection is no action"),
        ("oracle", "oracle names no reach"),
        ("restoration", "restoration is no class"),
    ];
    for (row, (label, words)) in rows[37..].iter().zip(shapes) {
        assert_eq!(name(row), format!("the catalog's {label} off its shape"));
        refuses(row, words);
    }
}

#[test]
fn the_catalog_head_and_budgets_are_fixed() {
    let rows = carried("the_catalog_head_and_budgets_are_fixed", 14);
    for row in &rows[..6] {
        refuses(row, "the head is not");
    }
    for row in &rows[6..] {
        refuses(row, "budgets are not");
    }
}

#[test]
fn each_package_keeps_the_budget_bindings_and_the_fault_action_the_ticket_fixes() {
    let rows = carried(
        "each_package_keeps_the_budget_bindings_and_the_fault_action_the_ticket_fixes",
        7,
    );
    refuses(
        rows[0],
        "GD-2 binds the budgets [('re-enrollment-drain', 'host-loss-multi-shard-staging')]",
    );
    refuses(
        rows[1],
        "GD-7 binds the budgets [('re-enrollment-drain', 'control-plane-outage-staging')]",
    );
    for row in &rows[2..5] {
        refuses(
            row,
            "GD-8 injection is no action with a fault-injection profile of the action \
             aws:ebs:pause-volume-io",
        );
    }
    refuses(rows[5], "GD-1 injection is no action with a null profile");
    refuses(rows[6], "GD-8 injection is no action");
}

#[test]
fn a_fault_injection_manifest_without_its_maps_is_refused_with_or_without_the_catalog() {
    let rows = carried(
        "a_fault_injection_manifest_without_its_maps_is_refused_with_or_without_the_catalog",
        10,
    );
    for pair in rows.chunks(2) {
        let (_, absent, _) = inputs(pair[1]);
        assert!(absent.gamedays.is_none());
        assert!(check_gameday_catalog(&absent, &BTreeSet::new(), &GAMEDAY_JUDGES) == Ok(None));
        for row in pair {
            refuses(
                row,
                "malformed fault-injection profiles: it holds no profiles map",
            );
        }
    }
}

#[test]
fn a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin() {
    let rows = carried(
        "a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin",
        1,
    );
    refuses(
        rows[0],
        "GD-1 bounds a clause that grades the floor items ['planned-handoff-staging']",
    );
}

#[test]
fn a_package_keeps_its_staging_safety_items_and_no_other_on_the_safety_floor() {
    let rows = carried(
        "a_package_keeps_its_staging_safety_items_and_no_other_on_the_safety_floor",
        3,
    );
    refuses(
        rows[0],
        "GD-1 holds the safety floor items [], not the items",
    );
    refuses(
        rows[1],
        "GD-7 holds the safety floor items ['control-plane-outage-staging-safety'], not the items",
    );
    refuses(
        rows[2],
        "GD-9 holds the safety floor items ['census-full-staging'], not the items []",
    );
    let record = crate::readiness::record_support::record();
    let on_floor: BTreeSet<String> = items(record.get("items").expect("the items"))
        .iter()
        .map(members)
        .filter(|item| {
            item.get("floor") == Some(&text("safety")) && item.get("kind") == Some(&text("staging"))
        })
        .map(|item| string(item.get("id").expect("an id")).to_string())
        .collect();
    let fixed: BTreeSet<String> = GAMEDAY_SAFETY
        .iter()
        .flat_map(|(_, held)| held.iter().map(|id| id.to_string()))
        .collect();
    assert_eq!(on_floor, fixed);
}

fn labels(name: &str) -> Vec<String> {
    texts_of(
        recorded_item(name)
            .get("invalidators")
            .expect("invalidators"),
    )
}

#[test]
fn a_tabletop_item_is_invalidated_by_a_runbook_change() {
    let rows = carried("a_tabletop_item_is_invalidated_by_a_runbook_change", 1);
    assert!(labels("unknown-write-tabletop").contains(&"runbook".to_string()));
    refuses(
        rows[0],
        "GD-11 is a tabletop of a runbook, and its items ['unknown-write-tabletop'] lack the \
         runbook invalidator",
    );
}

#[test]
fn an_item_of_a_package_whose_oracle_reads_the_runbook_index_is_invalidated_by_a_runbook_change() {
    let rows = carried(
        "an_item_of_a_package_whose_oracle_reads_the_runbook_index_is_invalidated_by_a_runbook_change",
        3,
    );
    let indexed: Vec<String> = entries(&Value::Object(catalog()))
        .iter()
        .filter(|(_, entry)| {
            let oracle = members(members(entry).get("oracle").expect("an oracle"));
            string(oracle.get("expected").expect("an outcome")).contains(&Text::from(RUNBOOK_INDEX))
        })
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(indexed, ["GD-14"]);
    for named in ["safety-alarm-routing-staging", "paging-route-drill-staging"] {
        assert!(labels(named).contains(&"runbook".to_string()), "{named}");
    }
    refuses(
        rows[0],
        "GD-14's oracle reads the runbook index, and its items ['paging-route-drill-staging'] lack \
         the runbook invalidator",
    );
    assert!(!labels("census-full-staging").contains(&"runbook".to_string()));
    refuses(
        rows[1],
        "GD-9's oracle reads the runbook index, and its items ['census-full-staging'] lack the \
         runbook invalidator",
    );
    let (judged, _) = judged_by(&name(rows[2]));
    assert!(judged.get("GD-9").is_some());
}

#[test]
fn a_package_item_is_invalidated_by_a_guardrail_and_by_the_manifest_of_its_profile() {
    let rows = carried(
        "a_package_item_is_invalidated_by_a_guardrail_and_by_the_manifest_of_its_profile",
        3,
    );
    let owed = [
        ("census-full-staging", "GD-9", "guardrail", "['guardrail']"),
        (
            "unknown-write-tabletop",
            "GD-11",
            "guardrail",
            "['guardrail']",
        ),
        (
            "volume-impairment-hold-staging-safety",
            "GD-8",
            "manifest",
            "['guardrail', 'manifest']",
        ),
    ];
    for (row, (item, package, label, listed)) in rows.into_iter().zip(owed) {
        assert!(labels(item).contains(&label.to_string()), "{item}");
        refuses(
            row,
            &format!("{package} items ['{item}'] lack the invalidators {listed}"),
        );
    }
}

#[test]
fn a_catalog_file_that_holds_no_object_is_refused() {
    for row in carried("a_catalog_file_that_holds_no_object_is_refused", 2) {
        refuses(row, "the head is not");
    }
    let (_, null, _) = inputs(row("the catalog file holds null"));
    assert!(null.gamedays.is_none());
    let (_, empty, _) = inputs(row("the catalog file holds []"));
    assert_eq!(empty.gamedays, Some(Value::Array(Vec::new())));
}

#[test]
fn set_budgets_and_met_prerequisites_unblock_the_packages() {
    carried("set_budgets_and_met_prerequisites_unblock_the_packages", 1);
    let (judged, reasons) = judged_by("every budget set and every prerequisite met");
    assert_eq!(
        texts_of(reasons.get("gamedays").expect("the open packages")),
        ["GD-11 is blocked: it names no runbook to walk"]
    );
    assert_eq!(blocked(&judged, "GD-11"), ["it names no runbook to walk"]);
    assert!(blocked(&judged, "GD-2").is_empty());
    assert!(blocked(&judged, "GD-8").is_empty());
    assert!(texts_of(reasons.get("budgets").expect("the open budgets")).is_empty());
}

#[test]
fn a_package_lists_exactly_its_missing_prerequisites_and_its_own_null_budgets() {
    carried(
        "a_package_lists_exactly_its_missing_prerequisites_and_its_own_null_budgets",
        5,
    );
    let catalog = catalog();
    let prerequisites =
        |name| texts_of(entry(&catalog, name).get("prerequisites").expect("a list"));
    let gd2 = prerequisites("GD-2");
    let (mixed, reasons) = judged_by("GD-2 misses one prerequisite and origin-load is set");
    assert_eq!(
        blocked(&mixed, "GD-2"),
        [
            gd2[1].clone(),
            "budget re-enrollment-drain is null".to_string()
        ]
    );
    let others: Vec<String> = BUDGETS
        .iter()
        .filter(|(key, _)| *key != "origin-load")
        .map(|(key, _)| format!("budget {key} is null"))
        .collect();
    assert_eq!(
        texts_of(reasons.get("budgets").expect("the open budgets")),
        others
    );
    assert_eq!(gd2.len(), 6);
    assert!(gd2[4].starts_with("the run's evidence is bound to sources its judge can check"));
    let (unbound, _) = judged_by("GD-2's evidence is unbound");
    assert_eq!(blocked(&unbound, "GD-2"), [gd2[4].clone()]);
    let unverified = prerequisites("GD-14")
        .last()
        .expect("a prerequisite")
        .clone();
    assert!(unverified.starts_with(
        "the pinned runbook index holds, for every runbook a drilled alarm's catalog row names, an \
         entry whose `status` is"
    ));
    let (index, _) = judged_by("GD-14's index is unverified");
    assert_eq!(blocked(&index, "GD-14"), [unverified]);
    let gd5 = prerequisites("GD-5");
    assert_eq!(gd5.len(), 6);
    assert!(gd5[3].starts_with("the operator's read tools its runbooks' steps use"));
    assert!(gd5[4].contains("RB-zone-return step 3"));
    let (returned, _) = judged_by("GD-5's return is blocked");
    assert_eq!(blocked(&returned, "GD-5"), gd5[3..]);
    let (met, _) = judged_by("every prerequisite met");
    assert_eq!(
        blocked(&met, "GD-7"),
        ["budget re-enrollment-drain is null"]
    );
}

#[test]
fn an_unpinned_catalog_keeps_the_budgets_gate_open() {
    carried("an_unpinned_catalog_keeps_the_budgets_gate_open", 1);
    let (_, reasons) = judged_by("the catalog unpinned with every budget set");
    assert_eq!(
        texts_of(reasons.get("budgets").expect("the open budgets")),
        ["pin gamedays_sha256 is null, so the record pins no budget value"]
    );
}

#[test]
fn an_absent_catalog_lists_no_package_and_keeps_its_gates_open() {
    carried(
        "an_absent_catalog_lists_no_package_and_keeps_its_gates_open",
        2,
    );
    assert_eq!(
        expected(row("the catalog absent")).get("value"),
        Some(&Value::Null)
    );
    let (judged, reasons) = judged_by("the catalog absent, judged");
    assert!(judged.is_empty());
    assert_eq!(json::dump(&Value::Object(reasons)), json::dump(&json::parse(
        r#"{"budgets": ["the game-day catalog verification/readiness/gamedays.json is absent, so no budget value is set"]}"#,
    ).expect("JSON")));
}

#[test]
fn an_item_of_a_rehearsal_that_lists_a_runbook_is_invalidated_by_a_runbook_change() {
    let rows = carried(
        "an_item_of_a_rehearsal_that_lists_a_runbook_is_invalidated_by_a_runbook_change",
        4,
    );
    let listed = members(head().get("runbooks").expect("the committed runbook lists"));
    let modes = entries(&Value::Object(catalog()));
    let rehearsing: Vec<(String, Vec<String>)> = listed
        .iter()
        .filter(|(id, runbooks)| {
            let mode = members(modes.get_text(id).expect("a package")).get("mode");
            mode == Some(&text("rehearsal")) && !items(runbooks).is_empty()
        })
        .map(|(id, runbooks)| (id.to_string(), texts_of(runbooks)))
        .collect();
    let named = |id: &str, runbooks: &[&str]| {
        (
            id.to_string(),
            runbooks
                .iter()
                .map(|runbook| runbook.to_string())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        rehearsing,
        [
            named("GD-1", &["RB-handoff"]),
            named("GD-5", &["RB-zone-hold", "RB-zone-return"]),
            named("GD-12", &["RB-wave"]),
            named("GD-13", &["RB-rollback", "RB-wave"]),
        ]
    );
    let record = crate::readiness::record_support::record();
    let owing: Vec<String> = items(record.get("items").expect("the items"))
        .iter()
        .map(members)
        .filter(|item| match item.get("source") {
            Some(Value::String(source)) => rehearsing
                .iter()
                .any(|(id, _)| source.to_string() == format!("{GAMEDAY}:{id}")),
            _ => false,
        })
        .map(|item| string(item.get("id").expect("an id")).to_string())
        .collect();
    assert_eq!(owing.len(), 9);
    assert!(
        owing
            .iter()
            .all(|id| labels(id).contains(&"runbook".to_string()))
    );
    refuses(
        rows[0],
        "GD-5 rehearses the runbooks ['RB-zone-hold', 'RB-zone-return'], and its items \
         ['az-loss-return-staging'] lack the runbook invalidator",
    );
    assert!(outcome(rows[1]).is_ok(), "an empty list is the control");
    assert!(!labels("census-full-staging").contains(&"runbook".to_string()));
    let (causal, _) = judged_by(&name(rows[2]));
    assert!(causal.get("GD-9").is_some());
    let (listless, _) = judged_by(&name(rows[3]));
    assert!(listless.get("GD-1").is_some());
}

#[test]
fn a_catalog_whose_bytes_are_none_runs_no_rule_and_one_whose_bytes_stand_runs_them() {
    let quiet = row("the catalog's bytes absent beside a malformed catalog");
    let refused = row("the head's version");
    assert_eq!(outcome(quiet), Ok(Value::Null));
    refuses(refused, "the head is not");
    assert_eq!(differences(&input_value(quiet), &input_value(refused)), 1);
    assert_eq!(
        outcome(row("the catalog's bytes absent beside the catalog")),
        Ok(Value::Null)
    );
}

#[test]
fn packages_none_return_no_package_and_the_budgets_reason_alone() {
    let (judged, reasons) = judged_by("packages none");
    assert!(judged.is_empty());
    let keys: Vec<String> = reasons.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["budgets"]);
    let (base, base_reasons) = judged_by("the base context");
    assert_eq!(base.len(), 14);
    assert_eq!(base_reasons.len(), 2);
}

#[test]
fn a_package_that_names_a_null_budget_twice_lists_it_once() {
    let (judged, _) = judged_by("the base context");
    let catalog = catalog();
    let gd7 = entry(&catalog, "GD-7");
    let bounds: Vec<String> = items(gd7.get("hypothesis").expect("clauses"))
        .iter()
        .filter_map(|clause| match members(clause).get("bound") {
            Some(Value::String(bound)) => Some(bound.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(bounds, ["re-enrollment-drain", "re-enrollment-drain"]);
    let named: Vec<String> = blocked(&judged, "GD-7")
        .into_iter()
        .filter(|why| why.starts_with("budget "))
        .collect();
    assert_eq!(named, ["budget re-enrollment-drain is null"]);
}

#[test]
fn a_pin_of_the_catalog_held_twice_or_not_at_all_is_a_fault_and_once_is_read() {
    let (_, mut ctx, runbooks) = inputs(row("the base catalog"));
    assert!(check_gameday_catalog(&ctx, &runbooks, &GAMEDAY_JUDGES).is_ok());
    let pin = ctx
        .files
        .iter()
        .find(|(key, _)| *key == PIN)
        .expect("the catalog's pin")
        .clone();
    ctx.files.push(pin);
    let refusal = check_gameday_catalog(&ctx, &runbooks, &GAMEDAY_JUDGES).expect_err("a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        *refusal.sentence(),
        "the pinned files hold the member gamedays_sha256 twice"
    );
    ctx.files.retain(|(key, _)| *key != PIN);
    let refusal = check_gameday_catalog(&ctx, &runbooks, &GAMEDAY_JUDGES).expect_err("a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        *refusal.sentence(),
        "the pinned files hold no member gamedays_sha256"
    );
}

#[test]
fn each_fault_row_faults_where_the_recorded_run_raised() {
    let faults: Vec<_> = rows()
        .iter()
        .filter(|row| match differs(row).as_deref() {
            None => expected(row).get("fault").is_some(),
            Some(differs) => differs == "fault",
        })
        .collect();
    assert_eq!(faults.len(), 123);
    for row in faults {
        let refusal = outcome(row).expect_err("a fault");
        assert_eq!(refusal.kind(), Kind::Fault, "{}: {refusal}", name(row));
        let sentence = members(row).get("library").map(string);
        assert_eq!(Some(refusal.sentence()), sentence, "{}", name(row));
    }
}

#[test]
fn the_first_of_two_broken_rules_refuses_in_the_order_of_the_rules() {
    let mut ordered = 0;
    for row in rows() {
        let Some(order) = members(row).get("order") else {
            continue;
        };
        let [first, second] = <[Value; 2]>::try_from(items(order).to_vec()).expect("two rows");
        let sentence = |named: &Value| {
            let refusal = outcome(self::row(&string(named).to_string())).expect_err("a refusal");
            refusal.sentence().clone()
        };
        let both = outcome(row).expect_err("the pair is refused");
        assert_eq!(*both.sentence(), sentence(&first), "{}", name(row));
        assert_ne!(*both.sentence(), sentence(&second), "{}", name(row));
        ordered += 1;
    }
    assert_eq!(ordered, 30);
    refuses(
        row("GD-11 is a tabletop whose oracle reads the index"),
        "GD-11 is a tabletop of a runbook",
    );
}

#[test]
fn a_list_in_a_sentence_stands_sorted_where_the_rule_sorts_it_and_in_its_order_elsewhere() {
    for (named, words) in [
        (
            "two items cite GD-9 beside a package that grades another",
            "package GD-9 grades ['b-census', 'census-full-staging'], but the items citing it are \
             ['a-census', 'census-full-staging']",
        ),
        (
            "GD-5 rehearses its runbooks out of order",
            "GD-5 rehearses the runbooks ['RB-zone-return', 'RB-zone-hold']",
        ),
        (
            "GD-7's oracle reads the runbook index",
            "its items ['control-plane-outage-staging', 'reconciler-stop-staging', \
             'control-plane-outage-staging-safety', 'reconciler-stop-staging-safety']",
        ),
        (
            "wave-halt on the safety floor",
            "GD-12 holds the safety floor items ['deploy-restart-staging-safety', 'wave-halt']",
        ),
    ] {
        assert_outcome(row(named));
        refuses(row(named), words);
    }
}

#[test]
fn a_shape_the_earlier_checks_refuse_is_a_fault_where_the_script_reads_on() {
    let differing: Vec<String> = rows()
        .iter()
        .filter(|row| differs(row).as_deref() == Some("fault"))
        .map(name)
        .collect();
    assert_eq!(differing.len(), 47);
    for named in &differing {
        assert!(expected(row(named)).get("fault").is_none(), "{named}");
        let refusal = outcome(row(named)).expect_err("a fault");
        assert_eq!(refusal.kind(), Kind::Fault, "{named}: {refusal}");
    }
    assert_eq!(
        recorded_value(row(
            "the gamedays over an uncited item whose id is a number"
        )),
        recorded_value(row("the base context"))
    );
}

fn faults(row: &Value) -> bool {
    matches!(outcome(row), Err(refusal) if refusal.kind() == Kind::Fault)
}

#[test]
fn an_object_of_two_members_at_the_bound_takes_one_level_more_than_one_of_one_member_or_none() {
    for named in [
        "fis-pause holds a two-member object under 983 arrays",
        "fis-pause holds a one-member object under 983 arrays",
        "fis-pause holds a one-member object under 984 arrays",
        "fis-pause holds an empty object under 983 arrays",
        "fis-pause holds an empty object under 984 arrays",
    ] {
        assert_outcome(row(named));
        assert_eq!(changed(named), ["GD-8"], "{named}");
    }
    let named = "fis-pause holds a two-member object under 984 arrays";
    assert_outcome(row(named));
    assert_eq!(
        expected(row(named)).get("fault"),
        Some(&text("RecursionError"))
    );
    let refusal = outcome(row(named)).expect_err("a fault");
    assert_eq!(
        *refusal.sentence(),
        "the digest document of GD-8 nests deeper than 988 levels"
    );
}

#[test]
fn each_part_of_the_digest_document_faults_one_level_past_the_bound() {
    for (part, package, depths) in [
        ("the run rule", "GD-1", [987, 988]),
        ("origin-load's value", "GD-2", [985, 986]),
    ] {
        let [within, past] = depths.map(|depth| format!("{part} nested {depth} deep"));
        assert_outcome(row(&within));
        assert!(changed(&within).contains(&package.to_string()), "{within}");
        assert_outcome(row(&past));
        assert_eq!(
            expected(row(&past)).get("fault"),
            Some(&text("RecursionError")),
            "{past}"
        );
        let refusal = outcome(row(&past)).expect_err("a fault");
        assert_eq!(
            refusal.sentence().to_string(),
            format!("the digest document of {package} nests deeper than 988 levels")
        );
    }
}

#[test]
fn a_code_point_unassigned_in_unicode_13_stands_as_it_is_where_the_script_escapes_it() {
    let assigned = row("an item whose id ends in U+0377 cites GD-9");
    assert_outcome(assigned);
    refuses(assigned, "'census-full-staging\u{377}']");
    let unassigned = row("an item whose id ends in U+0378 cites GD-9");
    assert_outcome(unassigned);
    let script = string(expected(unassigned).get("refusal").expect("a refusal")).to_string();
    assert!(
        script.ends_with("'census-full-staging\\u0378']"),
        "{script}"
    );
    let library = outcome(unassigned).expect_err("a refusal");
    assert_eq!(
        library.sentence().to_string(),
        script.replace("\\u0378", "\u{378}")
    );
    let assigned = row("the base catalog under a table whose GD-2 judge ends in U+0377");
    assert_outcome(assigned);
    refuses(assigned, "GD-2 judge is not 'gameday-judge\u{377}'");
    let unassigned = row("the base catalog under a table whose GD-2 judge ends in U+0378");
    assert_outcome(unassigned);
    let script = string(expected(unassigned).get("refusal").expect("a refusal")).to_string();
    let library = outcome(unassigned).expect_err("a refusal");
    assert_eq!(
        library.sentence().to_string(),
        script.replace("\\u0378", "\u{378}")
    );
}

#[test]
fn a_package_off_the_catalogs_shape_is_a_fault_at_its_turn() {
    for (named, words) in [
        (
            "the gamedays over a package whose class is a number",
            "the package GD-1 is off the catalog's shape: malformed game-day catalog: GD-1 class is \
             neither null nor a text",
        ),
        (
            "a package whose class is nested 900 deep",
            "the package GD-1 is off the catalog's shape: malformed game-day catalog: GD-1 class is \
             neither null nor a text",
        ),
        (
            "a package whose class is nested 995 deep",
            "the package GD-1 is off the catalog's shape: malformed game-day catalog: GD-1 class is \
             neither null nor a text",
        ),
        (
            "the gamedays over a package whose runbooks hold a blank",
            "a package's runbooks are no list of filled texts",
        ),
        (
            "the gamedays over a package of another mode than its id fixes",
            "the package GD-9 is off the catalog's shape: malformed game-day catalog: GD-9 mode is \
             not causal, the mode GAMEDAY_MODES fixes",
        ),
        (
            "the gamedays over a package whose id differs from its key",
            "the package GD-9 holds another id",
        ),
    ] {
        assert_outcome(row(named));
        assert!(faults(row(named)), "{named}");
        let refusal = outcome(row(named)).expect_err("a fault");
        assert_eq!(*refusal.sentence(), words, "{named}");
    }
    assert!(
        expected(row("a package whose class is nested 900 deep"))
            .get("refusal")
            .is_some()
    );
    assert_eq!(
        expected(row("a package whose class is nested 995 deep")).get("fault"),
        Some(&text("RecursionError"))
    );
    let (_, empty) = judged_by("every budget set and every prerequisite met");
    assert!(
        texts_of(empty.get("gamedays").expect("the reasons"))
            .contains(&"GD-11 is blocked: it names no runbook to walk".to_string())
    );
}

#[test]
fn a_null_cell_behind_the_cell_that_cites_the_package_is_a_fault() {
    assert!(judged_by("GD-1 alone, judged").0.get("GD-1").is_some());
    let named = "GD-1 alone, judged over a null cell behind the cell that cites it";
    assert_outcome(row(named));
    assert!(expected(row(named)).get("value").is_some());
    assert!(faults(row(named)));
}

#[test]
fn nested_reads_an_explicit_null_leaf_as_none() {
    let empty = Value::Array(Vec::new());
    for leaf in [None, Some(&Value::Null)] {
        assert_eq!(nested(0, leaf), empty);
        assert_eq!(nested(1, leaf), empty);
        assert_eq!(nested(2, leaf), Value::Array(vec![empty.clone()]));
    }
    let leaf = Value::Object(Object::new());
    assert_eq!(nested(0, Some(&leaf)), leaf);
    assert_eq!(nested(1, Some(&leaf)), Value::Array(vec![leaf.clone()]));
}

#[test]
fn the_catalogs_budgets_are_read_at_the_first_packages_turn_and_a_later_shape_after_an_earlier_refusal()
 {
    let refused = row("GD-1 grading an item more");
    let unbudgeted =
        row("the gamedays over the catalog without its budgets beside GD-1 grading an item more");
    assert_eq!(
        fault_beside_refused(unbudgeted, refused),
        "the game-day catalog holds no member budgets"
    );
    let later = row(
        "the gamedays over a package of another mode than its id fixes beside GD-1 grading an item more",
    );
    assert_outcome(later);
    assert_eq!(
        outcome(later).expect_err("a refusal"),
        outcome(refused).expect_err("a refusal")
    );
}

#[test]
fn a_recorded_outcome_is_one_value_refusal_fault_or_difference() {
    let row = row("the gamedays over an uncited item whose id is a number");
    assert!(recorded_once(expected(row)));
    assert!(!recorded_once(&Object::new()));
    let mut both = expected(row).clone();
    both.insert("fault", text("KeyError"));
    assert!(!recorded_once(&both));
    let mut blank = Object::new();
    blank.insert("refusal", text(""));
    assert!(!recorded_once(&blank));
}

#[test]
fn a_judge_nested_past_the_bound_leaves_the_digests_as_they_were() {
    let named = "GD-8's judge nested 995 deep";
    let (_, ctx, _) = inputs(row(named));
    let packages = ctx.packages.as_ref().expect("the row's packages");
    let gd8 = members(packages.get("GD-8").expect("GD-8"));
    assert_eq!(depth(gd8.get("judge").expect("a judge")), 995);
    assert_outcome(row(named));
    assert!(changed(named).is_empty());
}

#[test]
fn the_catalog_reads_the_owning_judges_from_the_table_its_caller_passes() {
    let owned = row("GD-14 names the owning judge under a table that names GD-14");
    assert_eq!(
        owners(owned),
        [("GD-2", "gameday-judge"), ("GD-14", "gameday-judge")]
    );
    assert_outcome(owned);
    let fixed = row("GD-14 names the owning judge under the fixed table");
    assert_outcome(fixed);
    refuses(
        fixed,
        "GD-14 judge is not None, the owning judge GAMEDAY_JUDGES fixes",
    );
}

/// Four rows of `unchecked` call [`check_gamedays`] directly with a judge, a run rule, a budget's
/// value or an added member nested near the depth bounds, and one with GD-1 alone.
#[test]
fn a_row_of_package_steps_reads_packages_the_catalog_check_returns_but_for_the_nested_ones() {
    let mut unchecked = Vec::new();
    let mut admitted = Vec::new();
    for row in rows() {
        let stepped = matches!(members(row).get("packages"), Some(Value::Array(_)));
        if !stepped || faults(row) || members(row).get("beside").is_some() {
            continue;
        }
        let (_, ctx, runbooks) = inputs(row);
        if check_gameday_catalog(&ctx, &runbooks, &owners(row)) == Ok(ctx.packages.clone()) {
            admitted.push(name(row).to_string());
        } else {
            unchecked.push(name(row).to_string());
        }
    }
    assert!(admitted.contains(&"the recorded packages, judged".to_string()));
    assert_eq!(
        unchecked,
        [
            "GD-8's judge nested 995 deep",
            "the run rule nested 987 deep",
            "origin-load's value nested 985 deep",
            "GD-1 alone, judged",
            "GD-9 holds an extra member nested 986 deep",
        ]
    );
}

#[test]
fn a_refusal_ahead_of_a_later_fault_read_is_the_answer() {
    let mut paired = 0;
    for row in rows() {
        let Some(beside) = members(row).get("beside") else {
            continue;
        };
        let beside = self::row(&string(beside).to_string());
        assert_outcome(row);
        assert!(!faults(row), "{}", name(row));
        assert!(faults(beside), "{} faults alone", name(beside));
        paired += 1;
    }
    assert_eq!(paired, 20);
}

#[test]
fn the_reasons_and_the_lists_of_a_sentence_keep_the_order_their_rule_gives() {
    let (judged, reasons) = judged_by("GD-2's hypothesis reversed");
    let budgets: Vec<String> = (blocked(&judged, "GD-2").into_iter())
        .filter(|why| why.starts_with("budget "))
        .collect();
    assert_eq!(
        budgets,
        [
            "budget origin-load is null",
            "budget re-enrollment-drain is null"
        ]
    );
    let in_order = BUDGETS.map(|(budget, _)| format!("budget {budget} is null"));
    assert_eq!(texts_of(reasons.get("budgets").expect("budgets")), in_order);
    let (_, reasons) = judged_by("the catalog unpinned with its budgets null");
    let unpinned = texts_of(reasons.get("budgets").expect("budgets"));
    assert_eq!(
        unpinned[0],
        "pin gamedays_sha256 is null, so the record pins no budget value"
    );
    assert_eq!(unpinned[1..], in_order);
    let (_, reasons) =
        judged_by("every budget set, every prerequisite met and GD-11 names a runbook");
    for open in ["gamedays", "budgets"] {
        assert!(texts_of(reasons.get(open).expect("a reason list")).is_empty());
    }
    assert_eq!(changed("GD-7 names its second graded class"), ["GD-7"]);
    for (named, words) in [
        (
            "host-loss cites GD-7 over the record's items reversed",
            "grades items of ['control-plane-outage', 'reconciler-stop'] only",
        ),
        (
            "GD-7 names class store-outage over the record's items reversed",
            "grade the classes ['control-plane-outage', 'reconciler-stop']",
        ),
        (
            "two GD-7 items on the retention floor under its hypothesis reversed",
            "the floor items ['control-plane-outage-staging', 'reconciler-stop-staging']",
        ),
        (
            "two items of GD-7 lack the guardrail invalidator",
            "GD-7 items ['reconciler-stop-staging', 'control-plane-outage-staging-safety']",
        ),
    ] {
        assert_outcome(row(named));
        refuses(row(named), words);
    }
}

fn fault_of(row: &Value) -> String {
    let refusal = outcome(row).expect_err("a fault");
    assert_eq!(refusal.kind(), Kind::Fault, "{}: {refusal}", name(row));
    refusal.sentence().to_string()
}

fn packages_of(row: &Value) -> Object {
    let (_, ctx, _) = inputs(row);
    ctx.packages.expect("the row's packages")
}

/// `fault_beside_refused` returns the library's fault for `row`, whose control the script refuses:
/// the two rows record one refusal and their inputs differ in one member.
fn fault_beside_refused(row: &Value, control: &Value) -> String {
    assert_outcome(control);
    let refusal = outcome(control).expect_err("the control is refused");
    assert_eq!(refusal.kind(), Kind::Refused, "{}", name(control));
    assert_outcome(row);
    assert_eq!(expected(row), expected(control), "{}", name(row));
    assert_eq!(
        differences(&input_value(row), &input_value(control)),
        1,
        "{} differs from {} in one member",
        name(row),
        name(control)
    );
    fault_of(row)
}

#[test]
fn a_package_without_its_class_is_a_fault_at_its_turn_ahead_of_the_items_refusal() {
    let refused = row("GD-1 grading an item more");
    refuses(refused, "package GD-1 grades");
    let classless =
        row("the gamedays over a package without its class beside GD-1 grading an item more");
    assert_eq!(
        fault_beside_refused(classless, refused),
        "a package holds no member class"
    );
    let packages = packages_of(classless);
    let gd1 = members(packages.get("GD-1").expect("GD-1"));
    assert!(gd1.get("class").is_none());
    let matched = row("the gamedays over a package without its class");
    assert_outcome(matched);
    assert_eq!(expected(matched).get("fault"), Some(&text("KeyError")));
    assert_eq!(fault_of(matched), "a package holds no member class");
}

#[test]
fn a_later_package_without_its_class_waits_behind_an_earlier_refusal_and_its_own_mode_rule() {
    let later = row("the gamedays over GD-9 without its class");
    assert_outcome(later);
    let packages = packages_of(later);
    let gd9 = members(packages.get("GD-9").expect("GD-9"));
    assert!(gd9.get("class").is_none());
    assert_eq!(fault_of(later), "a package holds no member class");
    let behind = row("the gamedays over GD-9 without its class beside GD-1 grading an item more");
    assert_outcome(behind);
    assert_eq!(packages_of(behind), packages);
    assert_eq!(
        outcome(behind).expect_err("a refusal"),
        outcome(row("GD-1 grading an item more")).expect_err("a refusal")
    );
    let moded = row("the gamedays over a package of an unknown mode without its class");
    assert_outcome(moded);
    let packages = packages_of(moded);
    let gd1 = members(packages.get("GD-1").expect("GD-1"));
    assert!(gd1.get("class").is_none());
    assert_eq!(gd1.get("mode"), Some(&text("drill")));
    assert_eq!(
        fault_of(moded),
        fault_of(row("a package of an unknown mode"))
    );
    assert_eq!(
        fault_of(moded),
        "the package GD-1 is off the catalog's shape: malformed game-day catalog: GD-1 mode is not \
         rehearsal, the mode GAMEDAY_MODES fixes"
    );
}

#[test]
fn a_shape_fault_of_the_first_package_comes_ahead_of_a_refusal_of_the_last() {
    let refused = row("GD-14 grading an item more");
    refuses(refused, "package GD-14 grades");
    let first =
        row("the gamedays over prerequisites that are a number beside GD-14 grading an item more");
    assert_eq!(
        fault_beside_refused(first, refused),
        "the package GD-1 is off the catalog's shape: malformed game-day catalog: GD-1 \
         prerequisites are not 11 distinct texts"
    );
    let packages = packages_of(first);
    let ids: Vec<String> = packages.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(ids.first().map(String::as_str), Some("GD-1"));
    assert_eq!(ids.last().map(String::as_str), Some("GD-14"));
    let gd1 = members(packages.get("GD-1").expect("GD-1"));
    assert!(matches!(gd1.get("prerequisites"), Some(Value::Integer(_))));
}

#[test]
fn an_id_outside_the_fixed_list_and_a_refused_manifest_are_faults_at_the_packages_turn() {
    let outside = row("the gamedays over a package under an id outside the fixed list");
    assert_outcome(outside);
    let packages = packages_of(outside);
    let added = members(packages.get("GD-99").expect("GD-99"));
    assert_eq!(added.get("id"), Some(&text("GD-99")));
    assert!(GAMEDAYS.iter().all(|id| *id != "GD-99"));
    assert_eq!(
        expected(outside).get("refusal"),
        Some(&text(
            "malformed readiness record: package GD-99 grades ['census-full-staging'], but the \
             items citing it are []"
        ))
    );
    assert_eq!(fault_of(outside), "an entry's id has no fixed mode");
    let manifest = row("the gamedays over a manifest with a null row beside fis-pause");
    assert_outcome(manifest);
    let (_, ctx, _) = inputs(manifest);
    assert!(check_fis(&ctx).is_err());
    let base = crate::readiness::record_support::context(top());
    let pause = |fis: &Value| {
        members(members(fis).get("profiles").expect("profiles"))
            .get("fis-pause")
            .expect("fis-pause")
            .clone()
    };
    assert_eq!(pause(&ctx.fis), pause(&base.fis));
    assert_eq!(
        recorded_value(manifest),
        recorded_value(row("the base context"))
    );
    assert_eq!(
        fault_of(manifest),
        "the fault-injection profiles are of a shape check_fis refuses"
    );
    let refused = row("GD-1 grading an item more");
    for fault in [outside, manifest] {
        let earlier = row(&format!("{} beside GD-1 grading an item more", name(fault)));
        assert_outcome(earlier);
        assert_eq!(
            outcome(earlier).expect_err("a refusal"),
            outcome(refused).expect_err("a refusal")
        );
        assert_eq!(differences(&input_value(earlier), &input_value(fault)), 1);
        assert_eq!(differences(&input_value(earlier), &input_value(refused)), 1);
    }
    let later = row(&format!(
        "{} beside GD-14 grading an item more",
        name(manifest)
    ));
    assert_eq!(
        fault_beside_refused(later, row("GD-14 grading an item more")),
        "the fault-injection profiles are of a shape check_fis refuses"
    );
}

#[test]
fn the_digest_faults_over_a_manifest_it_cannot_read_and_an_entry_nested_past_the_bound() {
    for (named, class, words) in [
        (
            "GD-1 alone, judged over a manifest that is a list",
            "TypeError",
            "the digest of GD-1: the fault-injection profiles are no object",
        ),
        (
            "GD-1 alone, judged over a manifest without its profiles",
            "KeyError",
            "the digest of GD-1: no member profiles in the fault-injection profiles",
        ),
    ] {
        assert_outcome(row(named));
        assert_eq!(
            expected(row(named)).get("fault"),
            Some(&text(class)),
            "{named}"
        );
        assert_eq!(fault_of(row(named)), words, "{named}");
    }
    let within = "GD-9 holds an extra member nested 986 deep";
    let packages = packages_of(row(within));
    let gd9 = members(packages.get("GD-9").expect("GD-9"));
    assert_eq!(depth(gd9.get("extra").expect("the added member")), 986);
    assert_outcome(row(within));
    assert_eq!(changed(within), ["GD-9"]);
    let past = "GD-9 holds an extra member nested 987 deep";
    let packages = packages_of(row(past));
    let gd9 = members(packages.get("GD-9").expect("GD-9"));
    assert_eq!(depth(gd9.get("extra").expect("the added member")), 987);
    assert_outcome(row(past));
    assert_eq!(
        expected(row(past)).get("fault"),
        Some(&text("RecursionError"))
    );
    assert_eq!(
        fault_of(row(past)),
        "the digest document of GD-9 nests deeper than 988 levels"
    );
}

#[test]
fn each_edited_member_of_a_package_counts_as_one_difference() {
    let stepped = |steps: &str| {
        json::parse(&format!(
            r#"{{"name": "a row", "function": "check_gamedays", "packages": {steps}}}"#
        ))
        .expect("a row")
    };
    let recorded = input_value(row("the recorded packages, judged"));
    let base = input_value(row("the base context"));
    assert_eq!(differences(&base, &recorded), 0);
    let claim = r#"["set", ["GD-1", "claim"], "another claim"]"#;
    let class = r#"["drop", ["GD-9", "class"]]"#;
    let one = input_value(&stepped(&format!("[{claim}]")));
    assert_eq!(differences(&one, &recorded), 1);
    assert_eq!(differences(&one, &base), 1);
    let two = input_value(&stepped(&format!("[{claim}, {class}]")));
    assert_eq!(differences(&two, &recorded), 2);
    assert_eq!(differences(&two, &base), 2);
    let mode = r#"["set", ["GD-1", "mode"], "causal"]"#;
    let both = input_value(&stepped(&format!("[{claim}, {mode}]")));
    assert_eq!(differences(&both, &recorded), 2);
    assert_eq!(differences(&both, &base), 2);
    let reverse = r#"["reverse", []]"#;
    let reversed = input_value(&stepped(&format!("[{reverse}]")));
    assert_eq!(differences(&reversed, &recorded), 1);
    assert_eq!(differences(&reversed, &base), 1);
    let moved = input_value(&stepped(&format!("[{claim}, {reverse}]")));
    assert_eq!(differences(&moved, &recorded), 2);
    let added = input_value(row(
        "the gamedays over a package under an id outside the fixed list",
    ));
    assert_eq!(differences(&added, &base), 1);
    let catalog = input_value(row("GD-9 names class store-outage"));
    assert_eq!(differences(&catalog, &base), 1);
}

#[test]
fn each_value_rule_of_a_package_is_a_fault_through_the_gamedays_alone() {
    let rules = [
        (
            "a package whose claim is blank",
            "GD-9",
            "claim and not_claimed",
        ),
        (
            "a package that binds a budget its id does not fix",
            "GD-11",
            "binds the budgets [('alarm-delivery-time', 'unknown-write-tabletop')] to its items, \
             not the bindings [] GAMEDAY_BOUNDS fixes",
        ),
        (
            "a package that names no abort guardrail",
            "GD-9",
            "names no abort guardrail",
        ),
        (
            "a host-stopping package without a guardrail of its stop",
            "GD-2",
            "stops or restarts hosts, a partition or an AZ without the abort guardrails ['any \
             generation change', 'any CreateVolume by the reconciler principal']",
        ),
        (
            "a package whose restoration is of no fixed class",
            "GD-9",
            "restoration is no class of ['automatic', 'persistent-manual', 'destructive'] with its \
             steps",
        ),
        (
            "a host-stopping package whose restoration is automatic",
            "GD-2",
            "stops or restarts hosts, which stay down until an operator step, so its restoration \
             is not automatic",
        ),
        (
            "a tabletop whose restoration is destructive",
            "GD-11",
            "is a tabletop, which injects no fault and changes no state",
        ),
        (
            "a package with a prerequisite more than its id fixes",
            "GD-9",
            "prerequisites are not 5 distinct texts",
        ),
    ];
    for (label, package, words) in rules {
        let named = format!("the gamedays over {label}");
        let row = row(&named);
        assert_outcome(row);
        assert!(recorded_value(row).is_some(), "{named} records a value");
        assert_eq!(
            members(row).get("control"),
            Some(&text("the base context")),
            "{named}"
        );
        assert_eq!(
            fault_of(row),
            format!(
                "the package {package} is off the catalog's shape: malformed game-day catalog: \
                 {package} {words}"
            ),
            "{named}"
        );
    }
}

#[test]
fn a_package_admitted_under_a_callers_table_of_owning_judges_is_judged() {
    let named = "GD-2 names another judge under a table that names it, judged";
    assert_eq!(owners(row(named)), [("GD-2", "another-judge")]);
    let (_, ctx, runbooks) = inputs(row(named));
    let packages = ctx.packages.as_ref().expect("the admitted packages");
    let gd2 = members(packages.get("GD-2").expect("GD-2"));
    assert_eq!(gd2.get("judge"), Some(&text("another-judge")));
    let fixed = check_gameday_catalog(&ctx, &runbooks, &GAMEDAY_JUDGES).expect_err("a refusal");
    assert_eq!(fixed.kind(), Kind::Refused);
    assert!(
        fixed
            .sentence()
            .to_string()
            .contains("GD-2 judge is not 'gameday-judge'"),
        "{fixed}"
    );
    assert_outcome(row(named));
    assert!(changed(named).is_empty());
}

#[test]
fn a_class_that_cites_its_package_under_another_kinds_cell_first_is_held_to_its_own_cell() {
    let named = "census-full cites GD-9 under rehearsal ahead of staging";
    let (record, _, _) = inputs(row(named));
    let classes = members(record.get("classes").expect("classes"));
    let evidence = members(classes.get("census-full").expect("census-full"))
        .get("evidence")
        .expect("evidence");
    assert_eq!(
        json::dump(evidence),
        "{\"rehearsal\":[\"gameday:GD-9\"],\"staging\":[\"gameday:GD-9\"]}\n"
    );
    assert_outcome(row(named));
    assert!(outcome(row(named)).is_ok());
    let alone = row("census-full cites GD-9 under rehearsal alone");
    assert_outcome(alone);
    refuses(
        alone,
        "class census-full holds items GD-9 grades and cites it under no staging cell",
    );
    let elsewhere =
        row("census-full cites GD-9 under rehearsal ahead of a staging cell that cites a drill");
    let (record, _, _) = inputs(elsewhere);
    let classes = members(record.get("classes").expect("classes"));
    let evidence = members(classes.get("census-full").expect("census-full"))
        .get("evidence")
        .expect("evidence");
    assert_eq!(
        json::dump(evidence),
        "{\"rehearsal\":[\"gameday:GD-9\"],\"staging\":[\"drill:run-1\"]}\n"
    );
    assert_outcome(elsewhere);
    assert_eq!(
        members(elsewhere).get("control"),
        Some(&text(named)),
        "the passing twin is the control"
    );
    let refusal = outcome(elsewhere).expect_err("a refusal");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        *refusal.sentence(),
        "malformed readiness record: class census-full holds items GD-9 grades and cites it under \
         no staging cell"
    );
}

#[test]
fn a_floor_item_in_the_second_place_of_a_bounded_clause_is_refused() {
    let control = "GD-7 bounds one clause over two items";
    let (_, ctx, _) = inputs(row(control));
    let catalog = members(ctx.gamedays.as_ref().expect("a catalog")).clone();
    let gd7 = entry(&catalog, "GD-7");
    let bounded: Vec<Vec<String>> = items(gd7.get("hypothesis").expect("clauses"))
        .iter()
        .map(members)
        .filter(|clause| matches!(clause.get("bound"), Some(Value::String(_))))
        .map(|clause| texts_of(clause.get("items").expect("items")))
        .collect();
    assert_eq!(
        bounded,
        [["control-plane-outage-staging", "reconciler-stop-staging"]]
    );
    assert!(outcome(row(control)).is_ok());
    assert_eq!(changed(control), ["GD-7"]);
    let floored = row("the second item of GD-7's bounded clause on the retention floor");
    assert_outcome(floored);
    assert_eq!(members(floored).get("control"), Some(&text(control)));
    let refusal = outcome(floored).expect_err("a refusal");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        *refusal.sentence(),
        "malformed readiness record: GD-7 bounds a clause that grades the floor items \
         ['reconciler-stop-staging']: a missed budget is a gap an exception may cover"
    );
}

#[test]
fn a_runbook_the_index_holds_may_stand_twice_in_a_package() {
    let named = "GD-8 lists an indexed runbook twice";
    let (_, ctx, runbooks) = inputs(row(named));
    let catalog = entries(ctx.gamedays.as_ref().expect("a catalog"));
    let gd8 = members(catalog.get("GD-8").expect("GD-8"));
    assert_eq!(
        texts_of(gd8.get("runbooks").expect("runbooks")),
        ["RB-hold-device", "RB-hold-device"]
    );
    assert_eq!(runbooks.len(), 1);
    assert_outcome(row(named));
    assert_eq!(outcome(row(named)), Ok(text("entries")));
}
