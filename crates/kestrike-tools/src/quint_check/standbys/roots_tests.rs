use std::sync::LazyLock;

use super::roots::*;
use crate::json::{Object, Value};
use crate::quint_check::case_tests::{
    array, count, fields, object, pairs, projection, settings, text, texts,
};
use crate::quint_check::recorded_tests::{blobs, rows};
use crate::quint_check::{Case, Depth, Mutant, Projection, Settings, projection_cases};
use crate::red_green::tree::blob_id;

const RECORDED: &str = include_str!("roots_recorded.json");

fn member(name: &str) -> Vec<Value> {
    let blob = blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py"));
    rows(RECORDED, &blob, name).unwrap()
}

static TABLES: LazyLock<Vec<(String, Value)>> = LazyLock::new(|| {
    let tables: Vec<(String, Value)> = member("tables")
        .iter()
        .map(|row| {
            let row = object(row);
            assert_eq!(row.len(), 2, "{row:?}");
            let value = row.get("value").unwrap().clone();
            (text(row.get("name").unwrap()).into(), value)
        })
        .collect();
    assert_eq!(tables.len(), 65);
    for (at, (name, _)) in tables.iter().enumerate() {
        assert!(
            tables[..at].iter().all(|(before, _)| before != name),
            "{name} is recorded twice"
        );
    }
    tables
});

fn texts_value<T: AsRef<str>>(items: &[T]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(item.as_ref().into()))
            .collect(),
    )
}

fn pair_value((old, new): (&str, &str)) -> Value {
    texts_value(&[old, new])
}

fn pairs_value(items: &[(&str, &str)]) -> Value {
    Value::Array(items.iter().copied().map(pair_value).collect())
}

fn instance_value(instance: &Settings) -> Value {
    let mut members = Object::new();
    for (name, text) in instance.entries() {
        members.insert(name.as_str(), Value::String(text.as_str().into()));
    }
    Value::Object(members)
}

/// `rust_table` gives the named Rust table in the recording's JSON form.
fn rust_table(name: &str) -> Value {
    let instances: [(&str, &Settings); 8] = [
        ("CONSTANTS", &CONSTANTS),
        ("S2H", &S2H),
        ("S4", &S4),
        ("S3", &S3),
        ("S2E", &S2E),
        ("CROSS_BOTH", &CROSS_BOTH),
        ("DOUBLE", &DOUBLE),
        ("CROSS_END", &CROSS_END),
    ];
    let texts: [(&str, &str); 15] = [
        ("FULL_LINE", FULL_LINE),
        ("CURRENT_LINE", CURRENT_LINE),
        ("STANDBY_LINE", STANDBY_LINE),
        ("TAKEN_LINE", TAKEN_LINE),
        ("CENSUS_VERSION", CENSUS_VERSION),
        ("LIVE_LINE", LIVE_LINE),
        ("STALE_CHECK", STALE_CHECK),
        ("DESIGNATE_ORDER", DESIGNATE_ORDER),
        ("RESERVE_ORDER", RESERVE_ORDER),
        ("RELEASE_ORDER", RELEASE_ORDER),
        ("UNENROLLED_LINE", UNENROLLED_LINE),
        ("UNATTACHED_LINE", UNATTACHED_LINE),
        ("DROP_GUARD", DROP_GUARD),
        ("HELD_DROP", HELD_DROP),
        ("RECORD_GUARD", RECORD_GUARD),
    ];
    let lists: [(&str, &[(&str, &str)]); 20] = [
        ("IGNORES_CENSUS_VERSION", IGNORES_CENSUS_VERSION),
        ("SKIPS_STALE", SKIPS_STALE),
        ("CENSUS_FIRST", CENSUS_FIRST),
        ("SKIPS_CENSUS", SKIPS_CENSUS),
        ("STALE_REPORT", STALE_REPORT),
        ("PENDING_UNCOUNTED", PENDING_UNCOUNTED),
        ("OCCUPY_IGNORES_OWED", OCCUPY_IGNORES_OWED),
        ("OCCUPY_DURING_RESERVATION", OCCUPY_DURING_RESERVATION),
        ("IGNORES_RECORDING", IGNORES_RECORDING),
        ("IGNORES_HELD_RECORD", IGNORES_HELD_RECORD),
        ("STUCK_BOUND", STUCK_BOUND),
        ("ENROLL_BEFORE_ATTACH", ENROLL_BEFORE_ATTACH),
        ("IGNORES_LISTING", IGNORES_LISTING),
        ("FAILED_ATTACH_COMPLETES", FAILED_ATTACH_COMPLETES),
        ("ATTACH_BEFORE_RECORD", ATTACH_BEFORE_RECORD),
        ("ENDED_ATTACH_COMPLETES", ENDED_ATTACH_COMPLETES),
        ("CAPS_DISAGREE", CAPS_DISAGREE),
        ("ROLES_UNFILTERED", ROLES_UNFILTERED),
        ("RETRY_WITHOUT_REPLAN", RETRY_WITHOUT_REPLAN),
        ("RELEASE_FIRST", RELEASE_FIRST),
    ];
    let recipes: [(&str, &[String]); 18] = [
        ("RESERVED", &RESERVED),
        ("DESIGNATED", &DESIGNATED),
        ("DESIGNATING", &DESIGNATING),
        ("MOVE", &MOVE),
        ("RACING", &RACING),
        ("RENEWED", &RENEWED),
        ("BUMPED", &BUMPED),
        ("LOST_1", &LOST_1),
        ("CLAIMED", &CLAIMED),
        ("DOUBLE_LOSS", &DOUBLE_LOSS),
        ("DEPOSED", &DEPOSED),
        ("STORM", &STORM),
        ("STORM_TAKEOVER", &STORM_TAKEOVER),
        ("STORM_FREED", &STORM_FREED),
        ("STORM_CLAIMED", &STORM_CLAIMED),
        ("STORM_RACING", &STORM_RACING),
        ("OVERTAKEN", &OVERTAKEN),
        ("UNCOVERED", &UNCOVERED),
    ];
    let mut tables = vec![
        ("OCCUPY_HELD", pair_value(OCCUPY_HELD)),
        ("END_STANDBY", pair_value(END_STANDBY)),
        ("WITNESSES", texts_value(&WITNESSES)),
    ];
    tables.extend(instances.map(|(table, value)| (table, instance_value(value))));
    tables.extend(texts.map(|(table, value)| (table, Value::String(value.into()))));
    tables.extend(lists.map(|(table, value)| (table, pairs_value(value))));
    tables.extend(recipes.map(|(table, value)| (table, texts_value(value))));
    let mut named = tables.into_iter().filter(|(table, _)| *table == name);
    let value = named
        .next()
        .unwrap_or_else(|| panic!("no Rust table {name}"));
    assert!(named.next().is_none(), "two Rust tables {name}");
    value.1
}

/// The `rows` recorded tables starting at `first` must match their Rust counterparts.
fn hold(first: usize, rows: usize, head: &str) {
    assert_eq!(TABLES.len(), 65);
    assert_eq!(TABLES[first].0, head);
    for (name, value) in &TABLES[first..first + rows] {
        assert_eq!(&rust_table(name), value, "{name}");
    }
}

fn entries(value: &Value) -> Vec<(String, String)> {
    object(value)
        .iter()
        .map(|(name, text_value)| (name.to_str().unwrap().into(), text(text_value).into()))
        .collect()
}

fn same(rust: &Projection, recorded: &Value) {
    assert_eq!(object(recorded).len(), 5, "{recorded:?}");
    let raw = object(recorded).get("settings").unwrap();
    assert_eq!(rust.settings.settings().entries(), entries(raw));
    assert_eq!(
        rust.settings.bound(),
        text(object(raw).get("BOUND").unwrap())
    );
    assert_eq!(format!("{rust:?}"), format!("{:?}", projection(recorded)));
    let mutants: Vec<Mutant> = object(object(recorded).get("mutants").unwrap())
        .iter()
        .map(|(name, mutant)| {
            let [property, witness, changes] = array(mutant) else {
                panic!("bad mutant: {mutant:?}")
            };
            Mutant {
                name: name.to_str().unwrap().into(),
                property: text(property).into(),
                witness: text(witness).into(),
                mutations: pairs(changes),
            }
        })
        .collect();
    assert_eq!(
        format!("{:?}", rust.mutants),
        format!("Mutants({mutants:?})")
    );
}

fn hold_cases(cases: &[Case], recorded: &[Value]) {
    assert_eq!(cases.len(), recorded.len());
    for (case, row) in cases.iter().zip(recorded) {
        let raw = object(row);
        assert_eq!(raw.len(), 16, "{row:?}");
        assert_eq!(case.fields(), &fields(row));
        let depth = count(raw.get("depth").unwrap()).map(|depth| depth.to_string());
        assert_eq!(
            case.fields().depth.as_ref().map(Depth::as_str),
            depth.as_deref()
        );
        let settings = entries(raw.get("settings").unwrap());
        assert_eq!(case.fields().settings.entries(), settings);
    }
}

fn number(value: &Value) -> u32 {
    count(value).unwrap().to_string().parse().unwrap()
}

fn op_row(args: &[Value], value: &Value) -> Result<Vec<String>, String> {
    let recorded = array(value).len();
    let requests = number(&args[4]) as usize;
    if recorded.checked_sub(1) != Some(requests) {
        return Err(format!(
            "op{args:?} records {recorded} actions for {requests} requests"
        ));
    }
    let n = |at: usize| number(&args[at]);
    Ok(op(n(0), text(&args[1]), n(2), n(3), requests))
}

fn builders(name: &str) -> Vec<Object> {
    member("builders")
        .iter()
        .map(object)
        .filter(|row| text(row.get("builder").unwrap()) == name)
        .cloned()
        .collect()
}

#[test]
fn the_recording_names_the_trees_family_module_by_its_blob() {
    let family = blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/standbys_check.py"));
    assert_eq!(
        blobs(RECORDED).unwrap(),
        [("quint/standbys_check.py".to_owned(), family)]
    );
}

#[test]
fn the_instances_are_the_recorded_maps_in_their_order() {
    hold(0, 5, "CONSTANTS");
    assert_eq!(TABLES[4].0, "S2E");
    assert_eq!(CONSTANTS.entries().len(), 15);
}

#[test]
fn each_mutation_text_is_the_recorded_text_or_list_of_pairs() {
    hold(5, 36, "FULL_LINE");
    assert_eq!(TABLES[40].0, "RELEASE_FIRST");
}

#[test]
fn the_witnesses_and_the_named_recipes_and_overrides_are_the_recorded_values() {
    hold(41, 1, "WITNESSES");
    hold(42, 20, "RESERVED");
    assert_eq!(TABLES[61].0, "STORM_RACING");
    hold(63, 2, "OVERTAKEN");
    assert_eq!(TABLES[64].0, "UNCOVERED");
}

#[test]
fn the_roots_are_the_recorded_rows_in_order_with_every_member() {
    assert_eq!(TABLES[62].0, "PROJECTIONS");
    let recorded = object(&TABLES[62].1);
    assert_eq!(recorded.len(), 27);
    assert_eq!(PROJECTIONS.len(), 27);
    for ((name, root), (recorded_name, row)) in PROJECTIONS.iter().zip(recorded.iter()) {
        assert_eq!(Some(*name), recorded_name.to_str());
        same(root, row);
    }
}

#[test]
fn each_builder_gives_the_recorded_actions_for_every_argument_list_the_family_calls_it_with() {
    let arities = [
        ("op", 5, 34),
        ("reserve", 3, 14),
        ("designate", 3, 8),
        ("release", 2, 3),
        ("attach", 3, 5),
        ("both_reserve", 1, 2),
    ];
    for (builder, arity, calls) in arities {
        let rows = builders(builder);
        assert_eq!(rows.len(), calls, "{builder}");
        for (at, row) in rows.iter().enumerate() {
            let args = array(row.get("args").unwrap());
            assert!(
                rows[..at]
                    .iter()
                    .all(|before| before.get("args") != row.get("args")),
                "{builder}{args:?} is recorded twice"
            );
            assert_eq!(args.len(), arity, "{builder}{args:?}");
            let n = |at: usize| number(&args[at]);
            let actions = match builder {
                "op" => op_row(args, row.get("value").unwrap()).unwrap(),
                "reserve" => reserve(n(0), n(1), n(2)),
                "designate" => designate(n(0), n(1), n(2)),
                "release" => release(n(0), n(1)),
                "attach" => attach(n(0), n(1), n(2)),
                _ => both_reserve(n(0)),
            };
            assert_eq!(
                actions,
                texts(row.get("value").unwrap()),
                "{builder}{args:?}"
            );
        }
    }
    let named: usize = arities.iter().map(|(_, _, calls)| calls).sum();
    assert_eq!(member("builders").len(), named + 6 + 1);
}

#[test]
fn a_root_takes_six_steps_no_mutants_and_no_settings_where_none_is_given() {
    let rows = builders("root");
    let options: Vec<[bool; 4]> = rows
        .iter()
        .map(|row| {
            let args = object(row.get("args").unwrap());
            let empty = array(args.get("prefix").unwrap()).is_empty();
            let given = |key| args.get(key).is_some();
            [given("mutants"), given("settings"), given("steps"), empty]
        })
        .collect();
    assert_eq!(
        options,
        [
            [false, false, false, false],
            [true, false, false, false],
            [false, true, false, false],
            [false, false, true, false],
            [true, true, true, false],
            [true, true, false, true],
        ]
    );
    for row in rows {
        let args = object(row.get("args").unwrap());
        for (key, _) in args.iter() {
            let known = ["prefix", "witnesses", "mutants", "settings", "steps"];
            assert!(known.iter().any(|k| key.to_str() == Some(*k)), "{key:?}");
        }
        let witnesses = texts(args.get("witnesses").unwrap());
        let witnesses: Vec<&str> = witnesses.iter().map(String::as_str).collect();
        let mutants: Vec<_> = args.get("mutants").map_or_else(Vec::new, |mutants| {
            object(mutants)
                .iter()
                .map(|(name, mutant)| {
                    let [property, witness, changes] = array(mutant) else {
                        panic!("bad mutant: {mutant:?}")
                    };
                    let changes = pairs(changes);
                    let name = name.to_str().unwrap();
                    (name, text(property), text(witness), changes)
                })
                .collect()
        });
        let changes: Vec<Vec<(&str, &str)>> = mutants
            .iter()
            .map(|(.., changes)| {
                changes
                    .iter()
                    .map(|(a, b)| (a.as_str(), b.as_str()))
                    .collect()
            })
            .collect();
        let mutants: Vec<MutantRow> = mutants
            .iter()
            .zip(&changes)
            .map(|((name, property, witness, _), changes)| {
                (*name, *property, *witness, &changes[..])
            })
            .collect();
        let instance = args.get("settings").map(settings);
        let steps = args.get("steps").map(|steps| number(steps) as usize);
        let prefix = texts(args.get("prefix").unwrap());
        assert!(prefix.len() <= 2 && witnesses.len() <= 2 && mutants.len() <= 2);
        let made = root(prefix, &witnesses, &mutants, instance.as_ref(), steps);
        same(&made, row.get("value").unwrap());
        let cases = projection_cases("standbys", "made", &made).unwrap();
        hold_cases(&cases, array(row.get("cases").unwrap()));
    }
}

#[test]
fn an_overlay_keeps_its_base_order_replaces_a_name_in_place_and_appends_a_new_one() {
    let rows = builders("overlay");
    assert_eq!(rows.len(), 1);
    let [base, over] = array(rows[0].get("args").unwrap()) else {
        panic!("an overlay takes two maps")
    };
    let over = entries(over);
    let over: Vec<(&str, &str)> = over.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let base = settings(base);
    let position = |name: &str| base.entries().iter().position(|(key, _)| key == name);
    let replaced: Vec<_> = over
        .iter()
        .filter_map(|(name, text)| position(name).map(|at| (at, *name, *text)))
        .collect();
    let appended: Vec<_> = over
        .iter()
        .filter(|(name, _)| position(name).is_none())
        .collect();
    assert!(!replaced.is_empty() && !appended.is_empty(), "{over:?}");
    let made = overlay(&base, &over);
    assert_eq!(made.entries(), entries(rows[0].get("value").unwrap()));
    assert_eq!(made.entries().len(), 3);
    for (at, name, text) in replaced {
        assert_ne!(base.entries()[at].1, text, "{name}");
        assert_eq!(made.entries()[at], (name.into(), text.into()));
    }
    let (name, text) = appended[0];
    assert_eq!(
        made.entries()[base.entries().len()],
        ((*name).into(), (*text).into())
    );
    let ahead = overlay(
        &overlay(&Settings::default(), &[("CAP", "1"), ("ROLES", "2")]),
        &[("CAP", "3")],
    );
    assert_eq!(
        ahead.entries(),
        [("CAP".into(), "3".into()), ("ROLES".into(), "2".into())]
    );
}

#[test]
fn the_roots_give_the_recorded_cases_in_order_with_every_field() {
    hold_cases(&root_cases().unwrap(), &member("cases"));
}

#[test]
fn the_roots_give_27_safety_74_reach_and_21_mutant_cases() {
    let cases = root_cases().unwrap();
    let kinds = ["-safety", "-reach-", "-mutant-"].map(|kind| {
        cases
            .iter()
            .filter(|case| case.fields().name.contains(kind))
            .count()
    });
    assert_eq!(kinds, [27, 74, 21]);
    assert_eq!(cases.len(), 122);
}

/// `BOUND` is the exact decimal sum of the prefix's length and the steps,
/// also where the sum exceeds `usize::MAX`.
#[test]
fn a_roots_bound_is_the_exact_sum_of_its_prefix_length_and_its_steps() {
    let made = root(vec!["crash(0)".into()], &[], &[], None, Some(usize::MAX));
    let exact = usize::MAX as u128 + 1;
    assert_eq!(made.settings.bound(), exact.to_string());
    assert_eq!(
        made.settings.settings().entries(),
        [("BOUND".into(), exact.to_string())]
    );
    let cases = projection_cases("standbys", "wide", &made).unwrap();
    let depth = cases[0].fields().depth.as_ref().unwrap();
    assert_eq!(depth.as_str(), (exact + 1).to_string());
}

/// `op` panics with `capacity overflow` when the requested action list
/// exceeds a vector's capacity.
#[test]
#[should_panic(expected = "capacity overflow")]
fn an_op_with_more_requests_than_a_list_can_hold_fails_on_its_capacity() {
    op(0, "reserve", 1, 2, usize::MAX);
}

#[test]
fn a_root_replaces_a_bound_its_instance_holds_in_place() {
    let instance = overlay(
        &Settings::default(),
        &[("CAP", "2"), ("BOUND", "1"), ("ROLES", "3")],
    );
    let made = root(
        vec!["crash(0)".into()],
        &["w"],
        &[],
        Some(&instance),
        Some(4),
    );
    assert_eq!(
        made.settings.settings().entries(),
        [
            ("CAP".into(), "2".into()),
            ("BOUND".into(), "5".into()),
            ("ROLES".into(), "3".into())
        ]
    );
    assert_eq!(made.settings.bound(), "5");
}

#[test]
fn an_op_row_whose_request_count_differs_from_its_actions_is_refused_before_op_runs() {
    let args = |text| array(&crate::json::parse(text).unwrap()).to_vec();
    let value = |text| crate::json::parse(text).unwrap();
    let three = args(r#"[0, "reserve", 1, 2, 3]"#);
    let short = value(r#"["begin(0, \"reserve\", 1, 2)", "request(0)"]"#);
    assert_eq!(
        op_row(&three, &short).unwrap_err(),
        format!("op{three:?} records 2 actions for 3 requests")
    );
    assert_eq!(
        op_row(&three, &value("[]")).unwrap_err(),
        format!("op{three:?} records 0 actions for 3 requests")
    );
    let none = args(r#"[0, "reserve", 1, 2, 0]"#);
    let begin = value(r#"["begin(0, \"reserve\", 1, 2)"]"#);
    assert_eq!(op_row(&none, &begin).unwrap(), texts(&begin));
}
