//! `reclaim_recorded.json` supplies expected values for named reclaim data and expected results for the builder
//! calls it records.

use std::sync::LazyLock;

use super::reclaim::position;
use super::*;
use crate::json::Value;
use crate::quint_check::case_tests::{array, object, pairs, text, texts};
use crate::quint_check::recorded_tests;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("reclaim_recorded.json");

static SCRIPT_BLOB: LazyLock<String> =
    LazyLock::new(|| blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py")));

static VALUES: LazyLock<Vec<(String, Value)>> = LazyLock::new(|| {
    recorded_tests::rows(DOCUMENT, &SCRIPT_BLOB, "values")
        .unwrap()
        .iter()
        .map(|row| {
            let row = object(row);
            assert_eq!(row.len(), 2, "{row:?}");
            let name = text(row.get("name").unwrap()).to_owned();
            (name, row.get("value").unwrap().clone())
        })
        .collect()
});

static CALLS: LazyLock<Vec<(String, Vec<Value>, Value)>> = LazyLock::new(|| {
    recorded_tests::rows(DOCUMENT, &SCRIPT_BLOB, "calls")
        .unwrap()
        .iter()
        .map(|row| {
            let row = object(row);
            assert_eq!(row.len(), 3, "{row:?}");
            let function = text(row.get("function").unwrap()).to_owned();
            let args = array(row.get("args").unwrap()).to_vec();
            (function, args, row.get("result").unwrap().clone())
        })
        .collect()
});

fn value(name: &str) -> &'static Value {
    VALUES
        .iter()
        .find(|(recorded, _)| recorded == name)
        .map(|(_, value)| value)
        .unwrap_or_else(|| panic!("no recorded value {name}"))
}

fn pair(v: &Value) -> (String, String) {
    let [a, b] = array(v) else {
        panic!("expected pair: {v:?}")
    };
    (text(a).into(), text(b).into())
}

fn owned(replacement: Replacement) -> (String, String) {
    (replacement.0.to_owned(), replacement.1.to_owned())
}

fn number(v: &Value) -> u64 {
    let Value::Integer(n) = v else {
        panic!("expected an integer: {v:?}")
    };
    n.to_string().parse().unwrap()
}

fn depth(v: &Value) -> u32 {
    number(v).try_into().unwrap()
}

fn recipes() -> [(&'static str, &'static [String]); 46] {
    [
        ("RECLAIM_ROOTS_PAUSED", &RECLAIM_ROOTS_PAUSED),
        ("PAUSED_ENDED", &PAUSED_ENDED),
        ("LATE_REGISTER", &LATE_REGISTER),
        ("REGISTERED_ENDED", &REGISTERED_ENDED),
        ("REATTACHED", &REATTACHED),
        ("ENDED_PREDECESSOR", &ENDED_PREDECESSOR),
        ("RACED", &RACED),
        ("STALE_CAS", &STALE_CAS),
        ("FAILED_LATE", &FAILED_LATE),
        ("STALE_CAS_RECOVERY", &STALE_CAS_RECOVERY),
        ("REKEYED", &REKEYED),
        ("REKEYED_POLL", &REKEYED_POLL),
        ("REKEYED_SUCCESSOR", &REKEYED_SUCCESSOR),
        ("REKEYED_OLDER", &REKEYED_OLDER),
        ("REATTACHED_UNENROLLED", &REATTACHED_UNENROLLED),
        ("UNREGISTERED_PREEMPT", &UNREGISTERED_PREEMPT),
        ("ENDED_ARM", &ENDED_ARM),
        ("UNREGISTERED_ARM", &UNREGISTERED_ARM),
        ("PAIR_DROPPED_ARM", &PAIR_DROPPED_ARM),
        ("LISTED_KEY_REMOVED_ARM", &LISTED_KEY_REMOVED_ARM),
        ("MISSING_OWNER", &MISSING_OWNER),
        ("ENDED_BEFORE_REPORT_2", &ENDED_BEFORE_REPORT_2),
        ("OWNER_ENDED", &OWNER_ENDED),
        ("FOREIGN_POLL", &FOREIGN_POLL),
        ("DEPOSED_SERVING", &DEPOSED_SERVING),
        ("SUPERSEDED_POLL", &SUPERSEDED_POLL),
        ("RECLAIMED_3", &RECLAIMED_3),
        ("RACING_POLL", &RACING_POLL),
        ("DROPPED_KEY_HOLDER", &DROPPED_KEY_HOLDER),
        ("DROPPED_KEY_RESTART", &DROPPED_KEY_RESTART),
        ("ENDED_PREEMPT_MOVES", &ENDED_PREEMPT_MOVES),
        ("REJUDGED_HOLDER", &REJUDGED_HOLDER),
        ("DRAINING_OWNER_ENDED", &DRAINING_OWNER_ENDED),
        ("DRAIN_LOSS", &DRAIN_LOSS),
        ("DRAIN_STATUS", &DRAIN_STATUS),
        ("DRAIN_OBSERVE", &DRAIN_OBSERVE),
        ("OWN_KEY_ENDED", &OWN_KEY_ENDED),
        ("SELF_PREEMPT_UNREGISTERED", &SELF_PREEMPT_UNREGISTERED),
        ("SELF_PREEMPT_NON_HOLDER", &SELF_PREEMPT_NON_HOLDER),
        ("ABSENT_THEN_TAKEOVER", &ABSENT_THEN_TAKEOVER),
        ("PAUSED_ABSENT_REGISTERED", &PAUSED_ABSENT_REGISTERED),
        ("REPLACED", &REPLACED),
        ("TRANSFERRED_REATTACH", &TRANSFERRED_REATTACH),
        ("KEY_MAP_SPENT", &KEY_MAP_SPENT),
        ("DRAIN_DECIDED_PREEMPT", &DRAIN_DECIDED_PREEMPT),
        (
            "DRAIN_DECIDED_PREEMPT_TRANSFERRED",
            &DRAIN_DECIDED_PREEMPT_TRANSFERRED,
        ),
    ]
}

const TEXTS: [(&str, &str); 17] = [
    ("HOSTS_LINE", HOSTS_LINE),
    ("RECLAIM_INIT", RECLAIM_INIT),
    ("TENURE_KEY_REKEYS", TENURE_KEY_REKEYS),
    ("DEPOSED_REKEYS", DEPOSED_REKEYS),
    ("UNREGISTERED_ARM_END", UNREGISTERED_ARM_END),
    ("LISTED_KEY_REMOVED_END", LISTED_KEY_REMOVED_END),
    ("UNREGISTERED_END", UNREGISTERED_END),
    ("REJUDGED_HOLDER_END", REJUDGED_HOLDER_END),
    ("RECORDED", RECORDED),
    ("SELF_PREEMPT_END", SELF_PREEMPT_END),
    ("NON_HOLDER_PREEMPT_END", NON_HOLDER_PREEMPT_END),
    ("SELF_PREEMPT_UNREGISTERS", SELF_PREEMPT_UNREGISTERS),
    ("NON_HOLDER_UNREGISTERS_END", NON_HOLDER_UNREGISTERS_END),
    ("SELF_PREEMPT_RELEASES", SELF_PREEMPT_RELEASES),
    ("ISSUABLE", ISSUABLE),
    ("ENDABLE", ENDABLE),
    ("NAME_GUARD", NAME_GUARD),
];

fn replacements() -> [(&'static str, Replacement); 4] {
    [
        ("TAKEOVER_IGNORES_E", TAKEOVER_IGNORES_E),
        ("ACTIVE_ALONE", ACTIVE_ALONE),
        ("NO_END", NO_END),
        ("REFUSES_ENDED_HOLDER", *REFUSES_ENDED_HOLDER),
    ]
}

const OTHERS: [&str; 3] = ["RECLAIM_INVARIANTS", "FOUR", "RECLAIM_ROOTS"];

#[rustfmt::skip]
const NAMES: [&str; 70] = [
    "TAKEOVER_IGNORES_E", "HOSTS_LINE", "RECLAIM_INIT", "RECLAIM_INVARIANTS", "FOUR", "RECLAIM_ROOTS_PAUSED",
    "PAUSED_ENDED", "LATE_REGISTER", "REGISTERED_ENDED", "REATTACHED", "ENDED_PREDECESSOR", "RACED", "STALE_CAS",
    "FAILED_LATE", "STALE_CAS_RECOVERY", "REKEYED", "REKEYED_POLL", "REKEYED_SUCCESSOR", "REKEYED_OLDER",
    "TENURE_KEY_REKEYS", "DEPOSED_REKEYS", "REATTACHED_UNENROLLED", "UNREGISTERED_PREEMPT", "ENDED_ARM",
    "UNREGISTERED_ARM", "PAIR_DROPPED_ARM", "UNREGISTERED_ARM_END", "LISTED_KEY_REMOVED_ARM", "LISTED_KEY_REMOVED_END",
    "UNREGISTERED_END", "MISSING_OWNER", "ENDED_BEFORE_REPORT_2", "OWNER_ENDED", "FOREIGN_POLL", "DEPOSED_SERVING",
    "SUPERSEDED_POLL", "RECLAIMED_3", "RACING_POLL", "DROPPED_KEY_HOLDER", "DROPPED_KEY_RESTART",
    "ENDED_PREEMPT_MOVES", "REJUDGED_HOLDER", "REJUDGED_HOLDER_END", "RECORDED", "DRAINING_OWNER_ENDED",
    "DRAIN_LOSS", "DRAIN_STATUS", "DRAIN_OBSERVE", "OWN_KEY_ENDED", "SELF_PREEMPT_UNREGISTERED", "SELF_PREEMPT_END",
    "SELF_PREEMPT_NON_HOLDER", "NON_HOLDER_PREEMPT_END", "SELF_PREEMPT_UNREGISTERS", "NON_HOLDER_UNREGISTERS_END",
    "SELF_PREEMPT_RELEASES", "ABSENT_THEN_TAKEOVER", "PAUSED_ABSENT_REGISTERED", "REPLACED", "TRANSFERRED_REATTACH",
    "KEY_MAP_SPENT", "DRAIN_DECIDED_PREEMPT", "DRAIN_DECIDED_PREEMPT_TRANSFERRED",
    "ACTIVE_ALONE", "ISSUABLE", "ENDABLE", "NAME_GUARD",
    "NO_END", "REFUSES_ENDED_HOLDER", "RECLAIM_ROOTS",
];

#[test]
fn the_recording_holds_the_70_names_in_order_and_each_falls_in_one_compared_group() {
    let names: Vec<&str> = VALUES.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, NAMES);
    let mut compared: Vec<&str> = recipes().iter().map(|(name, _)| *name).collect();
    compared.extend(TEXTS.iter().map(|(name, _)| *name));
    compared.extend(replacements().iter().map(|(name, _)| *name));
    compared.extend(OTHERS);
    compared.sort_unstable();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(compared, sorted);
    let before_guards = names.iter().position(|name| *name == "ACTIVE_ALONE");
    assert_eq!(before_guards, Some(63));
}

#[test]
fn every_named_value_builds_without_a_stop() {
    let built = recipes().len() + FOUR.len() + RECLAIM_ROOTS.len();
    assert_eq!(built, 46 + 1 + 4);
    assert_eq!(REFUSES_ENDED_HOLDER.0, TAKEOVER_HOLDER);
}

#[test]
fn the_46_named_recipes_are_the_recorded_lists() {
    for (name, ours) in recipes() {
        assert_eq!(ours, texts(value(name)), "{name}");
    }
}

#[test]
fn the_17_texts_are_the_recorded_texts() {
    for (name, ours) in TEXTS {
        assert_eq!(ours, text(value(name)), "{name}");
    }
}

#[test]
fn the_four_replacements_the_invariants_and_four_are_the_recorded_values() {
    for (name, ours) in replacements() {
        assert_eq!(owned(ours), pair(value(name)), "{name}");
    }
    assert_eq!(NO_END.0, ENDABLE);
    assert_eq!(REFUSES_ENDED_HOLDER.0, TAKEOVER_HOLDER);
    assert_eq!(
        RECLAIM_INVARIANTS.as_slice(),
        texts(value("RECLAIM_INVARIANTS"))
    );
    assert_eq!(*FOUR, pairs(value("FOUR")));
}

#[test]
fn the_four_roots_are_the_recorded_rows_in_order() {
    let recorded: Vec<(String, Vec<String>, u64)> = array(value("RECLAIM_ROOTS"))
        .iter()
        .map(|row| {
            let [name, root] = array(row) else {
                panic!("a root row is its name and its root: {row:?}")
            };
            let [prefix, turns] = array(root) else {
                panic!("a root is its prefix and its turns: {root:?}")
            };
            (text(name).to_owned(), texts(prefix), number(turns))
        })
        .collect();
    let ours: Vec<(String, Vec<String>, u64)> = RECLAIM_ROOTS
        .iter()
        .map(|(name, prefix, turns)| (name.to_string(), prefix.clone(), *turns as u64))
        .collect();
    assert_eq!(ours, recorded);
    assert_eq!(RECLAIM_ROOTS[3].1, *RECLAIM_ROOTS_PAUSED);
}

#[test]
fn each_builder_gives_the_recorded_result_on_each_recorded_argument_list() {
    let mut asked: Vec<(&str, String)> = Vec::new();
    for (function, args, result) in CALLS.iter() {
        let call = format!("{function}{args:?}");
        match (function.as_str(), args.as_slice()) {
            ("hosts", [n]) => assert_eq!(hosts(number(n)), pair(result), "{call}"),
            ("constant", [name, old, new]) => {
                let ours = constant(text(name), number(old), number(new));
                assert_eq!(ours, pair(result), "{call}")
            }
            ("processes", [n]) => assert_eq!(processes(number(n)), pairs(result), "{call}"),
            ("chain_settings", [d]) => {
                assert_eq!(chain_settings(depth(d)), pairs(result), "{call}")
            }
            ("r_takeover", [h, p]) => {
                assert_eq!(r_takeover(text(h), number(p)), texts(result), "{call}")
            }
            ("r_cas", [h, p]) => assert_eq!(r_cas(text(h), number(p)), texts(result), "{call}"),
            ("r_end", [i]) => assert_eq!(r_end(number(i)), texts(result), "{call}"),
            ("r_attach", [h, i]) => {
                assert_eq!(r_attach(text(h), number(i)), texts(result), "{call}")
            }
            ("r_reclaim", [i]) => assert_eq!(r_reclaim(number(i)), texts(result), "{call}"),
            ("chain", [d]) => assert_eq!(chain(depth(d)), texts(result), "{call}"),
            _ => panic!("unknown call {call}"),
        }
        asked.push((function, crate::json::line(&Value::Array(args.clone()))));
    }
    let count = |builder: &str| asked.iter().filter(|(f, _)| *f == builder).count();
    let counts = [
        "hosts",
        "constant",
        "r_takeover",
        "r_cas",
        "r_end",
        "r_attach",
        "r_reclaim",
        "processes",
        "chain",
        "chain_settings",
    ]
    .map(count);
    assert_eq!(counts, [4, 12, 12, 9, 4, 6, 3, 2, 4, 4]);
    assert_eq!(counts.iter().sum::<usize>(), asked.len());
    let args = |builder: &str| -> Vec<String> {
        asked
            .iter()
            .filter(|(f, _)| *f == builder)
            .map(|(_, a)| a.clone())
            .collect()
    };
    assert_eq!(args("hosts"), ["[3]", "[4]", "[5]", "[6]"]);
    assert_eq!(args("processes"), ["[5]", "[6]"]);
    assert_eq!(args("chain"), ["[2]", "[3]", "[4]", "[5]"]);
    assert_eq!(args("chain_settings"), ["[2]", "[3]", "[4]", "[5]"]);
    assert_eq!(args("r_reclaim"), ["[2]", "[3]", "[4]"]);
    assert_eq!(args("r_end"), ["[1]", "[2]", "[3]", "[4]"]);
    let attaches = [
        "h2\", 4", "h2\", 5", "h3\", 3", "h4\", 4", "h5\", 5", "h6\", 6",
    ];
    assert_eq!(args("r_attach"), attaches.map(|a| format!("[\"{a}]")));
    let cases = [
        "h1\", 3", "h1\", 4", "h2\", 2", "h2\", 4", "h2\", 5", "h3\", 2", "h3\", 3", "h4\", 4",
        "h5\", 5",
    ];
    assert_eq!(args("r_cas"), cases.map(|a| format!("[\"{a}]")));
    let takeovers = [
        "h1\", 3", "h1\", 5", "h2\", 2", "h2\", 3", "h2\", 4", "h3\", 2", "h3\", 3", "h3\", 4",
        "h4\", 3", "h4\", 4", "h5\", 5", "h6\", 6",
    ];
    assert_eq!(args("r_takeover"), takeovers.map(|a| format!("[\"{a}]")));
    let constants = [
        "EMAX\", 3, 4",
        "EMAX\", 3, 5",
        "EMAX\", 3, 6",
        "EMAX\", 3, 7",
        "MAX_EVENTS\", 4, 3",
        "MAX_EVENTS\", 4, 4",
        "MAX_EVENTS\", 4, 5",
        "MAX_EVENTS\", 4, 6",
        "REQUESTS\", 4, 4",
        "REQUESTS\", 4, 5",
        "REQUESTS\", 4, 6",
        "REQUESTS\", 4, 7",
    ];
    assert_eq!(args("constant"), constants.map(|a| format!("[\"{a}]")));
}

#[test]
fn a_chain_attaches_each_loop_hop_from_the_fourth_host_on_and_its_last_hop() {
    let count =
        |recipe: &[String], prefix: &str| recipe.iter().filter(|a| a.starts_with(prefix)).count();
    let shallow = chain(2);
    assert_eq!(count(&shallow, "nameStandby("), 1);
    assert_eq!(count(&shallow, "takeoverCrash("), 1);
    let attaches = [2, 3, 4, 5].map(|d| count(&chain(d), "recordAttach("));
    assert_eq!(attaches, [1, 1, 2, 3]);
    assert!(chain(4).contains(&"recordAttach(\"h4\")".to_owned()));
    assert!(!chain(3).contains(&"recordAttach(\"h3\")".to_owned()));
}

#[test]
fn a_cut_takes_the_first_position_of_its_action() {
    let recipe = ["a", "b", "a"].map(String::from);
    assert_eq!(position("VALUE", &recipe, "a"), 0);
    assert_eq!(position("VALUE", &recipe, "b"), 1);
}

#[test]
#[should_panic(expected = "REKEYED: its recipe holds no action absent(1)")]
fn a_cut_at_an_action_its_recipe_lacks_stops_with_the_value_s_name_and_the_action() {
    position("REKEYED", &STALE_CAS, "absent(1)");
}
