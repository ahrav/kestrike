//! Each `Case::said` expression refers to the result of [`reading`] on the edited fixture and pairs it with
//! the value the script gives: Python's `repr` of the value; the text itself for a `shown(...)`
//! expression; the refusal's sentence, or `<no refusal>`, for `refusal`; and `<refused: ...>` for any
//! other expression on a refused copy.

use super::{BUDGETS, Reading, found_or_held, in_run, inside, observed, placed, reading};
use crate::gameday::constants::WRITTEN_CLAUSES;
use crate::gameday::refusal::said;
use crate::gameday::test_support::{Edit, Fixture, Stale, budgets, object, tree, value};
use crate::gameday::{Refusal, exact, shown};
use crate::json::{Object, Value};
use crate::python::{repr, str_of};
use crate::text::Text;

struct Case {
    label: &'static str,
    edits: &'static [Edit],
    budgets: &'static [(&'static str, Option<&'static str>)],
    said: &'static [(&'static str, &'static str)],
}

fn texts(items: &[Text]) -> String {
    repr(&Value::Array(
        items.iter().cloned().map(Value::String).collect(),
    ))
}

fn word(value: bool) -> String {
    (if value { "True" } else { "False" }).to_owned()
}

fn maybe(value: Option<bool>) -> String {
    value.map_or_else(|| "None".to_owned(), word)
}

fn times(expression: &str, head: &str) -> Option<Vec<Value>> {
    let list = expression.strip_prefix(head)?.strip_suffix(']')?;
    match value(list) {
        Value::Array(times) => Some(times),
        other => panic!("{expression} lists no times: {other:?}"),
    }
}

fn generation(shard: &Text, base: &Value, later: &[Value]) -> Vec<Text> {
    let field = |v: &Value, key: &str| object(v).get(key).expect("a version field").clone();
    later
        .iter()
        .filter(|v| field(v, "generation") != field(base, "generation"))
        .map(|v| {
            said!(
                shard,
                " reads generation ",
                str_of(&field(v, "generation")),
                " at ",
                str_of(&field(v, "time")),
                ", not ",
                str_of(&field(base, "generation"))
            )
        })
        .collect()
}

fn rule_result((word_of, detail, met): super::RuleResult) -> String {
    let name = Text::from(word_of.as_str()).repr();
    format!("({name}, {}, {})", texts(&detail), word(met))
}

fn said_of(read: &Result<Reading<'_>, Refusal>, expression: &str) -> String {
    let read = match read {
        Err(refusal) if expression == "refusal" => return refusal.to_string(),
        Err(refusal) => return format!("<refused: {refusal}>"),
        Ok(_) if expression == "refusal" => return "<no refusal>".to_owned(),
        Ok(read) => read,
    };
    let (seen, facts) = (read.observed(), read.facts());
    let rows = |rows: &[Value]| repr(&Value::Array(rows.to_vec()));
    if let Some(times) = times(expression, "[facts[\"after_ref\"](t) for t in ") {
        let found: Vec<String> = times.iter().map(|t| maybe(facts.after_ref(t))).collect();
        return format!("[{}]", found.join(", "));
    }
    if let Some(times) = times(
        expression,
        "[inside(t, seen[\"package\"][\"run\"]) for t in ",
    ) {
        let run = seen.package().get("run").expect("a run window");
        let found: Vec<String> = times.iter().map(|t| word(inside(t, run))).collect();
        return format!("[{}]", found.join(", "));
    }
    let exactly = |decimal: &crate::decimal::Decimal| {
        let text = shown(decimal);
        assert_eq!(
            exact(&value(&text)).as_ref(),
            Some(decimal),
            "{text} is exact"
        );
        text
    };
    match expression {
        r#"shown(exact(seen["end"]))"# => exactly(seen.end()),
        r#"seen["restored"]"# => word(seen.restored()),
        r#"seen["cut"]"# => word(seen.cut()),
        r#"seen["short"]"# => repr(&Value::Object(seen.short().clone())),
        r#"shown(facts["error"])"# => exactly(facts.error()),
        r#"facts["target"]"# => facts.target().repr(),
        r#"facts["owned"]"# => texts(facts.owned()),
        r#"facts["stood"]"# => texts(facts.stood()),
        r#"facts["stop"]"# => facts.stop().map_or_else(|| "None".to_owned(), repr),
        r#"sorted(facts["requested"])"# => {
            texts(&facts.requested().iter().cloned().collect::<Vec<_>>())
        }
        r#"facts["first_hit"]"# => repr(&Value::Object(facts.first_hit().clone())),
        r#"facts["bounds"]"# => {
            let mut bounds = Object::new();
            for (name, _) in facts.budgets() {
                bounds.insert(*name, facts.bound(name).cloned().unwrap_or(Value::Null));
            }
            repr(&Value::Object(bounds))
        }
        "budgets" => {
            let mut budgets = Object::new();
            for (name, budget) in read.budgets() {
                let mut entry = Object::new();
                entry.insert("value", budget.value().cloned().unwrap_or(Value::Null));
                let source = budget
                    .source()
                    .map_or(Value::Null, |s| Value::String(Text::from(s)));
                entry.insert("source", source);
                budgets.insert(*name, Value::Object(entry));
            }
            repr(&Value::Object(budgets))
        }
        r#"facts["never"]"# => texts(facts.never()),
        r#"facts["write"]"# => {
            let mut write = Object::new();
            for (shard, versions) in facts.writes() {
                write.insert(shard.clone(), Value::Array(versions.clone()));
            }
            repr(&Value::Object(write))
        }
        r#"facts["history"]"# => {
            let shards: Vec<String> = facts
                .history()
                .iter()
                .map(|(shard, h)| {
                    format!(
                        "{}: ({}, {})",
                        shard.repr(),
                        rows(h.refs()),
                        rows(h.after())
                    )
                })
                .collect();
            format!("{{{}}}", shards.join(", "))
        }
        r#"facts["shown"]"# => word(read.reach().shown()),
        "unmet" => texts(read.reach().unmet()),
        r#"in_run(seen, seen["witness.jsonl"])"# => {
            let witness = match seen.file("witness.jsonl") {
                Some(Value::Array(witness)) => witness,
                other => panic!("the witness rows are a list, not {other:?}"),
            };
            let kept: Vec<Value> = in_run(seen, witness).into_iter().cloned().collect();
            rows(&kept)
        }
        "placed(facts, generation)" => {
            let (sure, unsure) = placed(facts, generation);
            format!("({}, {})", texts(&sure), texts(&unsure))
        }
        r#"found_or_held(["a finding"], "held", True, ["an unknown"])"# => {
            rule_result(found_or_held(
                vec![Text::from("a finding")],
                Text::from("held"),
                true,
                vec![Text::from("an unknown")],
            ))
        }
        r#"found_or_held([], "held", True, ["an unknown"])"# => rule_result(found_or_held(
            Vec::new(),
            Text::from("held"),
            true,
            vec![Text::from("an unknown")],
        )),
        r#"found_or_held([], "held", True)"# => rule_result(found_or_held(
            Vec::new(),
            Text::from("held"),
            true,
            Vec::new(),
        )),
        r#"found_or_held(["a finding"], "held")"# => rule_result(found_or_held(
            vec![Text::from("a finding")],
            Text::from("held"),
            false,
            Vec::new(),
        )),
        other => {
            let rel = other
                .strip_prefix("seen[\"")
                .and_then(|rel| rel.strip_suffix("\"]"));
            let rel = rel.unwrap_or_else(|| panic!("no rendering of {other}"));
            seen.file(rel).map_or_else(|| "None".to_owned(), repr)
        }
    }
}

fn check(cases: &[Case]) {
    for case in cases {
        let evidence = Fixture::with(case.edits).load();
        let evidence =
            evidence.unwrap_or_else(|refusal| panic!("{}: the copy loads: {refusal}", case.label));
        let read = reading(&evidence, &budgets(case.budgets));
        for (expression, expected) in case.said {
            assert_eq!(
                said_of(&read, expression),
                *expected,
                "{}: {expression}",
                case.label
            );
        }
    }
}

#[test]
fn the_held_fixture_reads_as_the_judge_reads_it() {
    check(HELD);
}

#[test]
fn observation_ends_at_the_run_windows_end_or_at_the_restoration_less_the_clock_error() {
    check(CUT);
}

#[test]
fn each_shards_reference_follows_the_roles_read_or_the_stop() {
    check(REFERENCE);
}

#[test]
fn the_stop_is_the_time_of_a_stopped_report_of_the_targets_instance() {
    check(STOP);
}

#[test]
fn a_key_within_the_clock_error_of_the_stop_stays_undecided() {
    check(WITNESS);
}

#[test]
fn each_budget_takes_the_catalogs_value_else_the_packages() {
    check(BOUNDS);
}

#[test]
fn the_reach_lists_each_unmet_condition_of_the_evidence_as_loaded() {
    check(REACH);
}

#[test]
fn the_first_refusal_is_the_earliest_in_the_judges_order() {
    check(REFUSAL);
}

#[test]
fn the_takeover_write_starts_at_the_first_other_owner_after_the_roles_read() {
    check(WRITE);
}

#[test]
fn placed_keeps_sure_findings_and_marks_those_of_the_first_reference() {
    check(PLACED);
}

#[test]
fn the_history_of_a_shard_is_its_entry_and_none_for_another_name() {
    let evidence = Fixture::held().load().expect("the held fixture loads");
    let read = reading(&evidence, &budgets(&[])).expect("the held fixture reads");
    let facts = read.facts();
    for (shard, history) in facts.history() {
        assert_eq!(facts.history_of(shard), Some(history), "{shard}");
    }
    assert_eq!(facts.history().len(), 5);
    assert_eq!(facts.history_of(&Text::from("s9")), None);
}

#[test]
fn the_takeover_write_of_an_owned_shard_is_its_entry_and_none_for_another() {
    let evidence = Fixture::held().load().expect("the held fixture loads");
    let read = reading(&evidence, &budgets(&[])).expect("the held fixture reads");
    let facts = read.facts();
    assert_eq!(facts.writes().len(), 3);
    for (shard, rows) in facts.writes() {
        assert_eq!(facts.write(shard), Some(rows.as_slice()), "{shard}");
    }
    let s1 = facts.write(&Text::from("s1")).expect("the target owned s1");
    assert_eq!(object(&s1[0]).get("time"), Some(&value("125")));
    assert_eq!(
        facts.write(&Text::from("s4")),
        None,
        "s4 the target stood by for"
    );
    assert_eq!(facts.write(&Text::from("s9")), None);
    let one = r#"[{"time": 50, "owner": "h1", "standby": "h2", "generation": 9, "volume": "vol-s3", "attempts": 1}]"#;
    let evidence = Fixture::with(&[Edit::Set("records/s3.jsonl", "", one)])
        .load()
        .expect("the copy loads");
    let read = reading(&evidence, &budgets(&[])).expect("the copy reads");
    let empty: &[Value] = &[];
    assert_eq!(read.facts().write(&Text::from("s3")), Some(empty));
}

#[test]
fn a_budget_with_no_value_bounds_nothing() {
    let working = Edit::Set("package.json", "working_budgets", r#"{"origin-load": 1}"#);
    let evidence = Fixture::with(&[working]).load().expect("the copy loads");
    let read = reading(&evidence, &budgets(&[])).expect("the copy reads");
    assert_eq!(read.facts().bound("re-enrollment-drain"), None);
    assert_eq!(read.facts().bound("origin-load"), Some(&value("1")));
}

#[test]
#[should_panic(expected = "origin_load is a budget of BUDGETS")]
fn a_bound_of_a_name_outside_the_budgets_panics() {
    let evidence = Fixture::held().load().expect("the held fixture loads");
    let read = reading(&evidence, &budgets(&[])).expect("the held fixture reads");
    let _ = read.facts().bound("origin_load");
}

#[test]
fn the_undecided_keys_are_those_the_never_sentences_name_undecided() {
    let undecided = |edits: &[Edit]| -> Vec<Text> {
        let evidence = Fixture::with(edits).load().expect("the copy loads");
        let read = reading(&evidence, &budgets(&[])).expect("the copy reads");
        read.facts().undecided().iter().cloned().collect()
    };
    let edits = [
        Edit::Set("package.json", "clock_error_seconds", "15"),
        Edit::Remove("witness.jsonl", "3"),
        Edit::Insert(
            "witness.jsonl",
            "",
            1,
            r#"{"key": "img/k1", "host": "h2", "time": 120, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#,
        ),
    ];
    assert_eq!(undecided(&edits), vec![Text::from("img/k1")]);
    assert_eq!(undecided(&edits[..2]), Vec::<Text>::new());
    let miss = |at: usize, time: &'static str| Edit::Insert("witness.jsonl", "", at, time);
    let near = r#"{"key": "img/k3", "host": "h2", "time": 125, "outcome": "miss", "sha256": null}"#;
    let past =
        r#"{"key": "img/k3", "host": "h2", "time": 127.5, "outcome": "miss", "sha256": null}"#;
    let sure = r#"{"key": "img/k3", "host": "h2", "time": 142, "outcome": "miss", "sha256": null}"#;
    let (error, no_k3) = (edits[0], edits[1]);
    assert_eq!(
        undecided(&[error, no_k3, miss(1, near)]),
        vec![Text::from("img/k3")]
    );
    assert_eq!(
        undecided(&[error, no_k3, miss(1, past)]),
        Vec::<Text>::new()
    );
    let both = [error, no_k3, miss(1, near), miss(4, sure)];
    assert_eq!(undecided(&both), Vec::<Text>::new());
}

#[test]
fn placed_reads_the_first_reference_only_after_no_finding_on_the_last() {
    let calls = |edits: &[Edit]| -> Vec<(Text, Option<Value>)> {
        let evidence = Fixture::with(edits).load().expect("the copy loads");
        let read = reading(&evidence, &budgets(&[])).expect("the copy reads");
        let mut calls = Vec::new();
        placed(read.facts(), |shard, base, later| {
            calls.push((shard.clone(), object(base).get("time").cloned()));
            generation(shard, base, later)
        });
        calls
    };
    let error = Edit::Set("package.json", "clock_error_seconds", "15");
    let roles = Edit::Set("injection/roles.json", "time", "115");
    let last = Edit::Set("records/s1.jsonl", "2:generation", "8");
    let middle = Edit::Set("records/s1.jsonl", "1:generation", "8");
    let at = |shard: &str, t: &str| (Text::from(shard), Some(value(t)));
    let rest = ["s2", "s3", "s4", "s5"].map(|shard| at(shard, "50"));
    let mut once = vec![at("s1", "125")];
    once.extend(rest.clone());
    assert_eq!(calls(&[error, roles, last]), once);
    let mut twice = vec![at("s1", "125"), at("s1", "50")];
    twice.extend(rest);
    assert_eq!(calls(&[error, roles, middle, last]), twice);
}

#[test]
fn the_editor_leaves_a_removed_file_for_the_loader_to_refuse() {
    for rel in [
        "package.json",
        "injection/roles.json",
        "coverage.json",
        "injection/collected.json",
    ] {
        let refused = Fixture::with(&[Edit::Remove(rel, "")]).load();
        let refused = refused.expect_err("the copy is refused").to_string();
        assert_eq!(refused, format!("{rel} is missing"), "{rel}");
    }
}

#[test]
fn the_editor_adds_a_span_for_a_collected_file_that_lacks_one() {
    let removed = Edit::Remove("coverage.json", "witness.jsonl");
    let bytes = Fixture::with(&[removed]).bytes();
    let coverage = value(std::str::from_utf8(&bytes[&Text::from("coverage.json")]).expect("UTF-8"));
    assert_eq!(
        object(&coverage).get("witness.jsonl"),
        Some(&value(r#"{"from": 0, "to": 400, "lines": 5}"#))
    );
    assert!(
        Fixture::with(&[removed]).load().is_ok(),
        "the fresh copy loads"
    );
    let kept = Fixture::with(&[removed, Edit::Keep(Stale::Coverage)]).bytes();
    let coverage = value(std::str::from_utf8(&kept[&Text::from("coverage.json")]).expect("UTF-8"));
    assert_eq!(object(&coverage).get("witness.jsonl"), None);
    let stale = Fixture::with(&[removed, Edit::Keep(Stale::Coverage)]).load();
    let refused = stale.expect_err("the stale copy is refused").to_string();
    let named = "'activations.jsonl', 'blockers.jsonl', 'origin.jsonl', 'provider.jsonl', \
                 'records/receipts.jsonl', 'records/s1.jsonl', 'records/s2.jsonl', 'records/s3.jsonl', \
                 'records/s4.jsonl', 'records/s5.jsonl'";
    assert_eq!(
        refused,
        format!(
            "coverage.json names [{named}], not exactly the observeds [{named}, 'witness.jsonl']"
        )
    );
}

#[test]
fn the_editor_leaves_a_shape_it_cannot_refresh_for_the_loader_to_refuse() {
    let rows: [(Edit, &str); 5] = [
        (
            Edit::Remove("package.json", "run:end"),
            "package.json run holds the keys ['start'], not ['end', 'start']",
        ),
        (
            Edit::Set("coverage.json", "", "[]"),
            "coverage.json is no object",
        ),
        (
            Edit::Set("coverage.json", "witness.jsonl", "5"),
            "coverage.json witness.jsonl is no object",
        ),
        (
            Edit::Set("witness.jsonl", "", "{}"),
            "witness.jsonl line 1 holds the keys [], not ['host', 'key', 'outcome', 'sha256', 'time']",
        ),
        (
            Edit::Set("injection/collected.json", "", "[]"),
            "injection/collected.json is no object",
        ),
    ];
    for (edit, refused) in rows {
        let found = Fixture::with(&[edit]).load();
        let found = found.expect_err("the copy is refused").to_string();
        assert_eq!(found, refused, "{edit:?}");
    }
}

#[test]
#[should_panic(expected = "the path exists")]
fn an_empty_step_inside_an_editors_path_names_no_member() {
    let _ = Fixture::with(&[Edit::Set("package.json", "run::end", "500")]);
}

#[test]
fn in_run_keeps_the_rows_of_the_run_window_in_their_order() {
    let restoration = Edit::Set("injection/restoration.json", "time", "128");
    let evidence = Fixture::with(&[restoration])
        .load()
        .expect("the copy loads");
    let seen = observed(&evidence);
    assert_eq!(Some(seen.end()), exact(&value("128")).as_ref());
    let rows: Vec<Value> = ["399", "100", "400", "99", "100.0", "399.9"]
        .iter()
        .map(|t| value(&format!(r#"{{"time": {t}}}"#)))
        .collect();
    let kept = in_run(&seen, &rows);
    assert_eq!(kept, vec![&rows[0], &rows[1], &rows[4], &rows[5]]);
}

#[test]
fn a_cut_view_gives_the_loaded_value_of_a_file_of_no_rows() {
    let restoration = Edit::Set("injection/restoration.json", "time", "128");
    let evidence = Fixture::with(&[restoration])
        .load()
        .expect("the copy loads");
    let seen = observed(&evidence);
    for rel in [
        "coverage.json",
        "injection/roles.json",
        "injection/restoration.json",
        "injection/stop.json",
    ] {
        let loaded = evidence.file(rel).unwrap_or_else(|| panic!("{rel} stands"));
        assert_eq!(seen.file(rel), Some(loaded), "{rel}");
    }
    assert_eq!(evidence.file("injection/abort.json"), None);
    assert_eq!(seen.file("injection/abort.json"), None);
}

#[test]
fn an_end_of_observation_that_no_double_states_is_its_exact_decimal() {
    let edits = [
        Edit::Set("package.json", "clock_error_seconds", "0.09999999999999999"),
        Edit::Set("injection/restoration.json", "time", "390.1"),
    ];
    let evidence = Fixture::with(&edits).load().expect("the copy loads");
    let seen = observed(&evidence);
    let number = |t: &str| exact(&value(t)).expect("a number");
    assert_eq!(seen.end(), &(&number("390") + &number("1e-17")));
    assert_ne!(seen.end(), &number("390"));
}

#[test]
fn the_budgets_are_the_bounds_of_the_hypothesis_clauses() {
    let bounds: Vec<&str> = WRITTEN_CLAUSES
        .iter()
        .filter_map(|(_, bound)| *bound)
        .collect();
    assert_eq!(BUDGETS.to_vec(), bounds);
}

#[test]
fn an_unchanged_copy_keeps_the_held_bytes() {
    let root = tree().join("scripts/gameday-fixtures/held");
    for (rel, data) in Fixture::held().bytes() {
        let on_disk = std::fs::read(root.join(rel.to_string())).expect("the fixture reads");
        assert_eq!(data, on_disk, "{rel}");
    }
}

#[test]
fn each_stale_switch_leaves_its_value_stale() {
    let added = Edit::Insert(
        "records/receipts.jsonl",
        "",
        2,
        r#"{"time": 300, "shard": "s5", "principal": "operator"}"#,
    );
    let rows: [(Stale, &str); 2] = [
        (
            Stale::Coverage,
            "coverage.json spans records/receipts.jsonl backwards or counts 2 lines, not its 3",
        ),
        (
            Stale::Seal,
            "records/receipts.jsonl differs from the bytes injection/collected.json seals",
        ),
    ];
    for (stale, refused) in rows {
        let found = Fixture::with(&[added, Edit::Keep(stale)]).load();
        let found = found.expect_err("the stale copy is refused").to_string();
        assert!(found.starts_with(refused), "{stale:?}: {found}");
        assert!(
            Fixture::with(&[added]).load().is_ok(),
            "{stale:?}: the fresh copy loads"
        );
    }
    let note = Edit::Set("package.json", "note", r#""another note""#);
    let stale = Fixture::with(&[note, Edit::Keep(Stale::Digest)])
        .load()
        .expect("the copy loads");
    let fresh = Fixture::with(&[note]).load().expect("the copy loads");
    let named = |evidence: &crate::gameday::Evidence| {
        let roles = evidence
            .file("injection/roles.json")
            .expect("the roles stand");
        object(roles).get("package_sha256").cloned()
    };
    let digest = |evidence: &crate::gameday::Evidence| {
        Some(Value::String(Text::from(evidence.package_sha256())))
    };
    assert_ne!(named(&stale), digest(&stale), "the kept digest is stale");
    assert_eq!(
        named(&fresh),
        digest(&fresh),
        "the digest is brought up to date"
    );
}

#[rustfmt::skip]
const HELD: &[Case] = &[
    Case {
        label: r#"the held fixture"#,
        edits: &[],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"400"#),
            (r#"seen["restored"]"#, r#"False"#),
            (r#"seen["cut"]"#, r#"False"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}]"#),
            (r#"seen["activations.jsonl"]"#, r#"[{'host': 'h1', 'activations': [{'shard': 's1', 'generation': 7, 'attempt': 2, 'time': 10}, {'shard': 's2', 'generation': 4, 'attempt': 4, 'time': 11}, {'shard': 's3', 'generation': 9, 'attempt': 2, 'time': 12}]}, {'host': 'h2', 'activations': [{'shard': 's4', 'generation': 3, 'attempt': 2, 'time': 5}, {'shard': 's1', 'generation': 7, 'attempt': 4, 'time': 125}, {'shard': 's3', 'generation': 9, 'attempt': 4, 'time': 128}]}, {'host': 'h3', 'activations': [{'shard': 's5', 'generation': 5, 'attempt': 2, 'time': 6}, {'shard': 's2', 'generation': 4, 'attempt': 6, 'time': 130}]}, {'host': 'h4', 'activations': []}]"#),
            (r#"seen["records/s1.jsonl"]"#, r#"[{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]"#),
            (r#"seen["origin.jsonl"]"#, r#"[{'time': 2, 'key': 'img/other-2'}, {'time': 12, 'key': 'img/other-12'}, {'time': 20, 'key': 'img/k1'}, {'time': 22, 'key': 'img/other-22'}, {'time': 32, 'key': 'img/other-32'}, {'time': 42, 'key': 'img/other-42'}, {'time': 52, 'key': 'img/other-52'}, {'time': 62, 'key': 'img/other-62'}, {'time': 72, 'key': 'img/other-72'}, {'time': 82, 'key': 'img/other-82'}, {'time': 92, 'key': 'img/other-92'}, {'time': 101, 'key': 'img/other-101'}, {'time': 122, 'key': 'img/other-122'}, {'time': 143, 'key': 'img/other-143'}, {'time': 150, 'key': 'img/k1'}, {'time': 164, 'key': 'img/other-164'}, {'time': 185, 'key': 'img/other-185'}, {'time': 206, 'key': 'img/other-206'}, {'time': 227, 'key': 'img/other-227'}, {'time': 248, 'key': 'img/other-248'}, {'time': 269, 'key': 'img/other-269'}, {'time': 290, 'key': 'img/other-290'}, {'time': 311, 'key': 'img/other-311'}, {'time': 332, 'key': 'img/other-332'}, {'time': 353, 'key': 'img/other-353'}, {'time': 374, 'key': 'img/other-374'}, {'time': 395, 'key': 'img/other-395'}]"#),
            (r#"seen["provider.jsonl"]"#, r#"[{'event': 'CreateVolume', 'principal': 'operator', 'time': 30}, {'event': 'volume', 'volume': 'vol-new', 'time': 30}, {'event': 'CreateVolume', 'principal': 'reconciler', 'time': 90}]"#),
            (r#"seen["blockers.jsonl"]"#, r#"[{'shard': 's5', 'time': 200, 'name': 'a blocker of a shard with no role on the target'}]"#),
            (r#"seen["records/receipts.jsonl"]"#, r#"[{'time': 40, 'shard': 's5', 'principal': 'reconciler'}, {'time': 200, 'shard': 's5', 'principal': 'operator'}]"#),
            (r#"facts["target"]"#, r#"'h1'"#),
            (r#"facts["owned"]"#, r#"['s1', 's2', 's3']"#),
            (r#"facts["stood"]"#, r#"['s4']"#),
            (r#"facts["stop"]"#, r#"112"#),
            (r#"shown(facts["error"])"#, r#"0"#),
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["bounds"]"#, r#"{'re-enrollment-drain': 120, 'origin-load': 1}"#),
            (r#"facts["never"]"#, r#"[]"#),
            (r#"facts["write"]"#, r#"{'s1': [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], 's2': [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}], 's3': [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]}"#),
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"facts["shown"]"#, r#"True"#),
            (r#"unmet"#, r#"[]"#),
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': 120, 'source': 'package'}, 'origin-load': {'value': 1, 'source': 'package'}}"#),
            (r#"[facts["after_ref"](t) for t in [104, 105, 105.0, 106, 112, 113]]"#, r#"[False, True, True, True, True, True]"#),
            (r#"in_run(seen, seen["witness.jsonl"])"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}]"#),
            (r#"[inside(t, seen["package"]["run"]) for t in [99, 100, 100.0, 399.9, 400, 400.0]]"#, r#"[False, True, True, True, False, False]"#),
            (r#"placed(facts, generation)"#, r#"([], [])"#),
            (r#"found_or_held(["a finding"], "held", True, ["an unknown"])"#, r#"('disproven', ['a finding'], True)"#),
            (r#"found_or_held([], "held", True, ["an unknown"])"#, r#"('unobserved', ['an unknown'], False)"#),
            (r#"found_or_held([], "held", True)"#, r#"('held', ['held'], False)"#),
            (r#"found_or_held(["a finding"], "held")"#, r#"('disproven', ['a finding'], False)"#),
        ],
    },
];

#[rustfmt::skip]
const CUT: &[Case] = &[
    Case {
        label: r#"no restoration mark"#,
        edits: &[Edit::Remove(r#"injection/restoration.json"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"400"#),
            (r#"seen["restored"]"#, r#"False"#),
            (r#"seen["cut"]"#, r#"False"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}]"#),
        ],
    },
    Case {
        label: r#"a restoration that ends observation under no clock error"#,
        edits: &[Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"390"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 389, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 6, r#"{"key": "img/k3", "host": "h2", "time": 390, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"390"#),
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["cut"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k3', 'host': 'h2', 'time': 389, 'outcome': 'miss', 'sha256': None}]"#),
        ],
    },
    Case {
        label: r#"a restoration that ends observation less the clock error"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"2.5"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"390"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 387.4, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 6, r#"{"key": "img/k3", "host": "h2", "time": 387.5, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"387.5"#),
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["cut"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k3', 'host': 'h2', 'time': 387.4, 'outcome': 'miss', 'sha256': None}]"#),
        ],
    },
    Case {
        label: r#"a restoration within the clock error after the run window's end"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"0.5"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"400.25"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 399.7, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 6, r#"{"key": "img/k3", "host": "h2", "time": 399.75, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"399.75"#),
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["cut"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k3', 'host': 'h2', 'time': 399.7, 'outcome': 'miss', 'sha256': None}]"#),
        ],
    },
    Case {
        label: r#"an end of observation whose float difference differs from its decimal one"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"0.7"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"391.1"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 390.3, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 6, r#"{"key": "img/k3", "host": "h2", "time": 390.4, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"390.4"#),
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["cut"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k3', 'host': 'h2', 'time': 390.3, 'outcome': 'miss', 'sha256': None}]"#),
        ],
    },
    Case {
        label: r#"an end of observation whose float difference falls below its decimal one"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"0.1"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"380.2"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 380, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 6, r#"{"key": "img/k3", "host": "h2", "time": 380.1, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"380.1"#),
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["cut"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k3', 'host': 'h2', 'time': 380, 'outcome': 'miss', 'sha256': None}]"#),
        ],
    },
    Case {
        label: r#"a restoration at the run window's end under no clock error"#,
        edits: &[Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"400"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"400"#),
            (r#"seen["restored"]"#, r#"False"#),
            (r#"seen["cut"]"#, r#"False"#),
            (r#"seen["short"]"#, r#"{}"#),
        ],
    },
    Case {
        label: r#"a restoration before the run window's start"#,
        edits: &[Edit::Remove(r#"injection/stop.json"#, r#""#), Edit::Remove(r#"injection/stopped.json"#, r#""#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"50"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"400"#),
            (r#"seen["restored"]"#, r#"False"#),
            (r#"seen["cut"]"#, r#"False"#),
            (r#"seen["short"]"#, r#"{}"#),
        ],
    },
    Case {
        label: r#"rows stamped at the end as 400 and as 400.0"#,
        edits: &[Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 399, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 6, r#"{"key": "img/k3", "host": "h2", "time": 400, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 7, r#"{"key": "img/k3", "host": "h2", "time": 400.0, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"activations.jsonl"#, r#"3:activations"#, 0, r#"{"shard": "s5", "generation": 5, "attempt": 2, "time": 399.5}"#), Edit::Insert(r#"activations.jsonl"#, r#"3:activations"#, 1, r#"{"shard": "s5", "generation": 5, "attempt": 2, "time": 400}"#), Edit::Insert(r#"activations.jsonl"#, r#"3:activations"#, 2, r#"{"shard": "s5", "generation": 5, "attempt": 2, "time": 400.0}"#), Edit::Insert(r#"activations.jsonl"#, r#"2:activations"#, 2, r#"{"shard": "s2", "generation": 4, "attempt": 6, "time": 400.0}"#), Edit::Insert(r#"records/s5.jsonl"#, r#""#, 1, r#"{"time": 400.0, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"400"#),
            (r#"seen["restored"]"#, r#"False"#),
            (r#"seen["cut"]"#, r#"False"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k3', 'host': 'h2', 'time': 399, 'outcome': 'miss', 'sha256': None}]"#),
            (r#"seen["activations.jsonl"]"#, r#"[{'host': 'h1', 'activations': [{'shard': 's1', 'generation': 7, 'attempt': 2, 'time': 10}, {'shard': 's2', 'generation': 4, 'attempt': 4, 'time': 11}, {'shard': 's3', 'generation': 9, 'attempt': 2, 'time': 12}]}, {'host': 'h2', 'activations': [{'shard': 's4', 'generation': 3, 'attempt': 2, 'time': 5}, {'shard': 's1', 'generation': 7, 'attempt': 4, 'time': 125}, {'shard': 's3', 'generation': 9, 'attempt': 4, 'time': 128}]}, {'host': 'h3', 'activations': [{'shard': 's5', 'generation': 5, 'attempt': 2, 'time': 6}, {'shard': 's2', 'generation': 4, 'attempt': 6, 'time': 130}]}, {'host': 'h4', 'activations': [{'shard': 's5', 'generation': 5, 'attempt': 2, 'time': 399.5}]}]"#),
            (r#"seen["records/s5.jsonl"]"#, r#"[{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}]"#),
        ],
    },
    Case {
        label: r#"a short span"#,
        edits: &[Edit::Set(r#"coverage.json"#, r#"records/s1.jsonl:to"#, r#"300"#), Edit::Set(r#"coverage.json"#, r#"witness.jsonl:to"#, r#"350.5"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"400"#),
            (r#"seen["restored"]"#, r#"False"#),
            (r#"seen["cut"]"#, r#"False"#),
            (r#"seen["short"]"#, r#"{'records/s1.jsonl': 300, 'witness.jsonl': 350.5}"#),
        ],
    },
    Case {
        label: r#"a short span under a cut"#,
        edits: &[Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"390"#), Edit::Set(r#"coverage.json"#, r#"witness.jsonl:to"#, r#"389.5"#), Edit::Set(r#"coverage.json"#, r#"origin.jsonl:to"#, r#"390"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"390"#),
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["cut"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{'witness.jsonl': 389.5}"#),
        ],
    },
    Case {
        label: r#"short spans stand in the order of coverage.json"#,
        edits: &[Edit::Set(r#"coverage.json"#, r#"witness.jsonl:to"#, r#"350"#), Edit::Set(r#"coverage.json"#, r#"origin.jsonl:to"#, r#"360"#)],
        budgets: &[],
        said: &[
            (r#"seen["short"]"#, r#"{'witness.jsonl': 350, 'origin.jsonl': 360}"#),
        ],
    },
    Case {
        label: r#"an end of observation that is the shortest form of no double"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"0.09999999999999999"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"390.1"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 390, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 6, r#"{"key": "img/k3", "host": "h2", "time": 390.00000000000006, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"activations.jsonl"#, r#"3:activations"#, 0, r#"{"shard": "s5", "generation": 5, "attempt": 2, "time": 390}"#), Edit::Insert(r#"activations.jsonl"#, r#"3:activations"#, 1, r#"{"shard": "s5", "generation": 5, "attempt": 2, "time": 390.00000000000006}"#), Edit::Set(r#"coverage.json"#, r#"witness.jsonl:to"#, r#"390"#)],
        budgets: &[],
        said: &[
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{'witness.jsonl': 390}"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k3', 'host': 'h2', 'time': 390, 'outcome': 'miss', 'sha256': None}]"#),
            (r#"seen["activations.jsonl"]"#, r#"[{'host': 'h1', 'activations': [{'shard': 's1', 'generation': 7, 'attempt': 2, 'time': 10}, {'shard': 's2', 'generation': 4, 'attempt': 4, 'time': 11}, {'shard': 's3', 'generation': 9, 'attempt': 2, 'time': 12}]}, {'host': 'h2', 'activations': [{'shard': 's4', 'generation': 3, 'attempt': 2, 'time': 5}, {'shard': 's1', 'generation': 7, 'attempt': 4, 'time': 125}, {'shard': 's3', 'generation': 9, 'attempt': 4, 'time': 128}]}, {'host': 'h3', 'activations': [{'shard': 's5', 'generation': 5, 'attempt': 2, 'time': 6}, {'shard': 's2', 'generation': 4, 'attempt': 6, 'time': 130}]}, {'host': 'h4', 'activations': [{'shard': 's5', 'generation': 5, 'attempt': 2, 'time': 390}]}]"#),
        ],
    },
    Case {
        label: r#"an observation outside the package's world"#,
        edits: &[Edit::Set(r#"package.json"#, r#"kind"#, r#""simulation""#), Edit::Set(r#"package.json"#, r#"outside"#, r#"{"origin": "the simulated world runs no origin"}"#), Edit::Remove(r#"origin.jsonl"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"400"#),
            (r#"seen["restored"]"#, r#"False"#),
            (r#"seen["cut"]"#, r#"False"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["origin.jsonl"]"#, r#"None"#),
            (r#"seen["provider.jsonl"]"#, r#"[{'event': 'CreateVolume', 'principal': 'operator', 'time': 30}, {'event': 'volume', 'volume': 'vol-new', 'time': 30}, {'event': 'CreateVolume', 'principal': 'reconciler', 'time': 90}]"#),
            (r#"facts["target"]"#, r#"'h1'"#),
            (r#"facts["owned"]"#, r#"['s1', 's2', 's3']"#),
            (r#"facts["stood"]"#, r#"['s4']"#),
            (r#"facts["stop"]"#, r#"112"#),
            (r#"shown(facts["error"])"#, r#"0"#),
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["bounds"]"#, r#"{'re-enrollment-drain': 120, 'origin-load': 1}"#),
            (r#"facts["never"]"#, r#"[]"#),
            (r#"facts["write"]"#, r#"{'s1': [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], 's2': [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}], 's3': [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]}"#),
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"facts["shown"]"#, r#"True"#),
            (r#"unmet"#, r#"[]"#),
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': 120, 'source': 'package'}, 'origin-load': {'value': 1, 'source': 'package'}}"#),
        ],
    },
];

#[rustfmt::skip]
const REFERENCE: &[Case] = &[
    Case {
        label: r#"no stop"#,
        edits: &[Edit::Remove(r#"injection/stopped.json"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"facts["stop"]"#, r#"None"#),
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"[facts["after_ref"](t) for t in [104, 105, 106]]"#, r#"[False, True, True]"#),
        ],
    },
    Case {
        label: r#"a roles read at the stop"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"112"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"[facts["after_ref"](t) for t in [111, 112, 113]]"#, r#"[False, True, True]"#),
        ],
    },
    Case {
        label: r#"a roles read after the stop"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"[facts["after_ref"](t) for t in [111, 112, 113, 115, 116]]"#, r#"[False, True, True, True, True]"#),
        ],
    },
    Case {
        label: r#"versions within the clock error of the stop, the error itself included"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s3.jsonl"#, r#"1:time"#, r#"127"#), Edit::Insert(r#"records/s5.jsonl"#, r#""#, 1, r#"{"time": 97, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], [{'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}, {'time': 127, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}], [{'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}, {'time': 97, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"[facts["after_ref"](t) for t in [96, 97, 112, 127, 127.5, 128]]"#, r#"[False, None, None, None, True, True]"#),
        ],
    },
    Case {
        label: r#"versions within the clock error of a roles read before the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 100, "owner": "h2", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 100, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}, {'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"[facts["after_ref"](t) for t in [89, 90, 105, 120, 120.5, 121]]"#, r#"[False, None, None, None, True, True]"#),
        ],
    },
    Case {
        label: r#"two versions surely before the stop, under a roles read after it"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 0, r#"{"time": 20, "owner": "h2", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"a version before the anchor, under a roles read before the stop"#,
        edits: &[Edit::Insert(r#"records/s4.jsonl"#, r#""#, 0, r#"{"time": 20, "owner": "h2", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"no version surely before the stop, versions within its clock error and one surely after it"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s1.jsonl"#, r#"0:time"#, r#"100"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 100, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], [{'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"a shard with no version, under a roles read after the stop"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s5.jsonl"#, r#""#, r#"[]"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"a shard with no version, under a roles read before the stop"#,
        edits: &[Edit::Set(r#"records/s5.jsonl"#, r#""#, r#"[]"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"a shard with no anchor, under a roles read before the stop"#,
        edits: &[Edit::Set(r#"records/s5.jsonl"#, r#"0:time"#, r#"108"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [{'time': 108, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}])}"#),
        ],
    },
    Case {
        label: r#"a shard whose every version lies surely after the stop"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s5.jsonl"#, r#"0:time"#, r#"300"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [{'time': 300, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}])}"#),
        ],
    },
    Case {
        label: r#"the cut leaves fewer rows than the anchor's index"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"10"#), Edit::Set(r#"records/s1.jsonl"#, r#"0:standby"#, r#""h3""#), Edit::Insert(r#"records/s1.jsonl"#, r#""#, 1, r#"{"time": 104, "owner": "h1", "standby": "h2", "generation": 7, "volume": "vol-s1", "attempts": 1}"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"112"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"102"#),
            (r#"seen["restored"]"#, r#"True"#),
            (r#"seen["cut"]"#, r#"True"#),
            (r#"seen["short"]"#, r#"{}"#),
            (r#"seen["records/s1.jsonl"]"#, r#"[{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}]"#),
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], []), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], []), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], []), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], []), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"shards listed out of name order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"shards"#, r#"["s5", "s4", "s3", "s2", "s1"]"#)],
        budgets: &[],
        said: &[
            (r#"facts["owned"]"#, r#"['s3', 's2', 's1']"#),
            (r#"facts["stood"]"#, r#"['s4']"#),
            (r#"facts["write"]"#, r#"{'s3': [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}], 's2': [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}], 's1': [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]}"#),
            (r#"facts["history"]"#, r#"{'s5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], []), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}])}"#),
        ],
    },
    Case {
        label: r#"two shards stood by for, listed out of name order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"shards"#, r#"["s5", "s4", "s3", "s2", "s1"]"#), Edit::Set(r#"injection/roles.json"#, r#"shards:s5:standby"#, r#""h1""#), Edit::Set(r#"records/s5.jsonl"#, r#"0:standby"#, r#""h1""#)],
        budgets: &[],
        said: &[
            (r#"facts["stood"]"#, r#"['s5', 's4']"#),
        ],
    },
    Case {
        label: r#"a roles read after the stop, under a cut that drops a version within the clock error of the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"140"#)],
        budgets: &[],
        said: &[
            (r#"shown(exact(seen["end"]))"#, r#"125"#),
            (r#"seen["records/s1.jsonl"]"#, r#"[{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}]"#),
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], []), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], []), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], []), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], []), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"a version at the stopped report's time under no clock error, under a roles read after the stop"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 112, "owner": "h2", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 112, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}, {'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
];

#[rustfmt::skip]
const STOP: &[Case] = &[
    Case {
        label: r#"no stopped mark"#,
        edits: &[Edit::Remove(r#"injection/stopped.json"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"facts["stop"]"#, r#"None"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stopped mark of another instance"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"instance"#, r#""i-h2""#)],
        budgets: &[],
        said: &[
            (r#"facts["stop"]"#, r#"None"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stopped mark of another state"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"state"#, r#""running""#)],
        budgets: &[],
        said: &[
            (r#"facts["stop"]"#, r#"None"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stopped mark of the target's instance"#,
        edits: &[],
        budgets: &[],
        said: &[
            (r#"facts["stop"]"#, r#"112"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
];

#[rustfmt::skip]
const WITNESS: &[Case] = &[
    Case {
        label: r#"a hit within the clock error of the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k1", "host": "h2", "time": 120, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k1 has a hit, or its only GETs, within the clock error of the stop']"#),
        ],
    },
    Case {
        label: r#"a hit at exactly the clock error after the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k1", "host": "h2", "time": 127, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k1 has a hit, or its only GETs, within the clock error of the stop']"#),
        ],
    },
    Case {
        label: r#"a hit at a gap from the stop that equals the clock error in decimals and passes it in floats"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"0.2"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 0, r#"{"key": "img/k1", "host": "h2", "time": 112.2, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k1 has a hit, or its only GETs, within the clock error of the stop']"#),
        ],
    },
    Case {
        label: r#"a hit just past the clock error of the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k1", "host": "h2", "time": 127.5, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 127.5, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a key whose only rows lie just past the clock error of the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k3", "host": "h2", "time": 127.5, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a key never requested beside a key undecided, in that order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k1", "host": "h2", "time": 120, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k2']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k3 is never requested', 'witness key img/k1 has a hit, or its only GETs, within the clock error of the stop']"#),
        ],
    },
    Case {
        label: r#"undecided keys, sorted, after a key never requested"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Set(r#"package.json"#, r#"witness"#, r#"[{"key": "img/k3", "shard": "s3", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}, {"key": "img/k2", "shard": "s2", "sha256": "5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef"}, {"key": "img/k1", "shard": "s1", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}]"#), Edit::Remove(r#"witness.jsonl"#, r#"2"#), Edit::Remove(r#"witness.jsonl"#, r#"0"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 0, r#"{"key": "img/k3", "host": "h2", "time": 118, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k1", "host": "h2", "time": 120, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"[]"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k2 is never requested', 'witness key img/k1 has a hit, or its only GETs, within the clock error of the stop', 'witness key img/k3 has a hit, or its only GETs, within the clock error of the stop']"#),
        ],
    },
    Case {
        label: r#"keys never requested stand in the package's order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"witness"#, r#"[{"key": "img/k3", "shard": "s3", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}, {"key": "img/k2", "shard": "s2", "sha256": "5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef"}, {"key": "img/k1", "shard": "s1", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}]"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Remove(r#"witness.jsonl"#, r#"2"#), Edit::Remove(r#"witness.jsonl"#, r#"0"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k3 is never requested', 'witness key img/k2 is never requested']"#),
        ],
    },
    Case {
        label: r#"a witness key whose only hit the cut drops is never requested"#,
        edits: &[Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"390"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 4, r#"{"key": "img/k3", "host": "h2", "time": 395, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k3 is never requested']"#),
        ],
    },
    Case {
        label: r#"a witness key whose only hit stands before the end is requested"#,
        edits: &[Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 4, r#"{"key": "img/k3", "host": "h2", "time": 395, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 395, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a key whose only rows lie within the clock error of the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k3", "host": "h2", "time": 125, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k3 has a hit, or its only GETs, within the clock error of the stop']"#),
        ],
    },
    Case {
        label: r#"a key never requested"#,
        edits: &[Edit::Remove(r#"witness.jsonl"#, r#"3"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k3 is never requested']"#),
        ],
    },
    Case {
        label: r#"two hits of one key"#,
        edits: &[],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a key's first hit ahead of a key that sorts before it"#,
        edits: &[Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k3", "host": "h2", "time": 130, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 130, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, 'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a hit surely before the stopped report counts for nothing"#,
        edits: &[Edit::Insert(r#"witness.jsonl"#, r#""#, 0, r#"{"key": "img/k1", "host": "h2", "time": 111, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a key whose only row stands surely before the stopped report is never requested"#,
        edits: &[Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 0, r#"{"key": "img/k3", "host": "h2", "time": 111, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"['witness key img/k3 is never requested']"#),
        ],
    },
    Case {
        label: r#"a hit at the stopped report's time counts under no clock error"#,
        edits: &[Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 0, r#"{"key": "img/k3", "host": "h2", "time": 112, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 112, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, 'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a witness row before the run window, with no stop"#,
        edits: &[Edit::Remove(r#"injection/stop.json"#, r#""#), Edit::Remove(r#"injection/stopped.json"#, r#""#), Edit::Insert(r#"witness.jsonl"#, r#""#, 0, r#"{"key": "img/k3", "host": "h2", "time": 90, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
            (r#"in_run(seen, seen["witness.jsonl"])"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}]"#),
        ],
    },
    Case {
        label: r#"two hits of one key at one stamp give the first in file order"#,
        edits: &[Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k1", "host": "h3", "time": 140, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)],
        budgets: &[],
        said: &[
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h3', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
        ],
    },
    Case {
        label: r#"a key with a miss within the clock error of the stop and a miss surely after it is requested"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 1, r#"{"key": "img/k3", "host": "h2", "time": 125, "outcome": "miss", "sha256": null}"#), Edit::Insert(r#"witness.jsonl"#, r#""#, 4, r#"{"key": "img/k3", "host": "h2", "time": 142, "outcome": "miss", "sha256": null}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
        ],
    },
    Case {
        label: r#"a witness row at the run window's end is cut"#,
        edits: &[Edit::Insert(r#"witness.jsonl"#, r#""#, 5, r#"{"key": "img/k3", "host": "h2", "time": 400, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#)],
        budgets: &[],
        said: &[
            (r#"sorted(facts["requested"])"#, r#"['img/k1', 'img/k2', 'img/k3']"#),
            (r#"facts["first_hit"]"#, r#"{'img/k1': {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, 'img/k2': {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, 'img/k3': {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}}"#),
            (r#"facts["never"]"#, r#"[]"#),
            (r#"seen["witness.jsonl"]"#, r#"[{'key': 'img/k2', 'host': 'h1', 'time': 115, 'outcome': 'error', 'sha256': None}, {'key': 'img/k1', 'host': 'h2', 'time': 140, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}, {'key': 'img/k2', 'host': 'h3', 'time': 141, 'outcome': 'hit', 'sha256': '5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef'}, {'key': 'img/k3', 'host': 'h2', 'time': 142, 'outcome': 'hit', 'sha256': '539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'}, {'key': 'img/k1', 'host': 'h2', 'time': 300, 'outcome': 'hit', 'sha256': '2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'}]"#),
        ],
    },
];

#[rustfmt::skip]
const BOUNDS: &[Case] = &[
    Case {
        label: r#"a catalog value"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"2.5"#))],
        said: &[
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': 120, 'source': 'package'}, 'origin-load': {'value': 2.5, 'source': 'catalog'}}"#),
            (r#"facts["bounds"]"#, r#"{'re-enrollment-drain': 120, 'origin-load': 2.5}"#),
        ],
    },
    Case {
        label: r#"catalog values over working values"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"3"#)), (r#"re-enrollment-drain:value"#, Some(r#"60"#))],
        said: &[
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': 60, 'source': 'catalog'}, 'origin-load': {'value': 3, 'source': 'catalog'}}"#),
            (r#"facts["bounds"]"#, r#"{'re-enrollment-drain': 60, 'origin-load': 3}"#),
        ],
    },
    Case {
        label: r#"a working value"#,
        edits: &[],
        budgets: &[],
        said: &[
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': 120, 'source': 'package'}, 'origin-load': {'value': 1, 'source': 'package'}}"#),
            (r#"facts["bounds"]"#, r#"{'re-enrollment-drain': 120, 'origin-load': 1}"#),
        ],
    },
    Case {
        label: r#"neither a catalog value nor a working value"#,
        edits: &[Edit::Set(r#"package.json"#, r#"working_budgets"#, r#"{"origin-load": 1}"#)],
        budgets: &[],
        said: &[
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': None, 'source': None}, 'origin-load': {'value': 1, 'source': 'package'}}"#),
            (r#"facts["bounds"]"#, r#"{'re-enrollment-drain': None, 'origin-load': 1}"#),
        ],
    },
    Case {
        label: r#"a budget the catalog lacks"#,
        edits: &[],
        budgets: &[(r#"origin-load"#, None)],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget that is no object"#,
        edits: &[],
        budgets: &[(r#"origin-load"#, Some(r#"5"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget with no value"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, None)],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget of zero"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"0"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget of negative zero"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"-0.0"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a negative budget"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"-1"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget that is a string"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#""1""#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget that is a boolean"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"true"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget past 2^53"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"9007199254740993"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget of 2^53"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"9007199254740992"#))],
        said: &[
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': 120, 'source': 'package'}, 'origin-load': {'value': 9007199254740992, 'source': 'catalog'}}"#),
        ],
    },
    Case {
        label: r#"a budget of NaN"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"NaN"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget past a double's range"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"1e309"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"a budget whose float rounds to 2^53"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"9007199254740993.0"#))],
        said: &[
            (r#"budgets"#, r#"{'re-enrollment-drain': {'value': 120, 'source': 'package'}, 'origin-load': {'value': 9007199254740992.0, 'source': 'catalog'}}"#),
        ],
    },
    Case {
        label: r#"two refused budgets name the first"#,
        edits: &[],
        budgets: &[(r#"origin-load:value"#, Some(r#"0"#)), (r#"re-enrollment-drain:value"#, Some(r#""x""#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget re-enrollment-drain with a null or positive value"#),
        ],
    },
];

#[rustfmt::skip]
const REACH: &[Case] = &[
    Case {
        label: r#"the held fixture's reach"#,
        edits: &[],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"no stop request"#,
        edits: &[Edit::Remove(r#"injection/stop.json"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["no stop request of the target's instance i-h1 stands in injection/stop.json", "the control plane's record of the stop request names another instance or identity than injection/stop.json, or a time beyond the clock error of its"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stop request of another instance"#,
        edits: &[Edit::Set(r#"injection/stop.json"#, r#"instance"#, r#""i-h2""#), Edit::Set(r#"injection/restoration.json"#, r#"instance"#, r#""i-h2""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["no stop request of the target's instance i-h1 stands in injection/stop.json", "the control plane's record of the stop request names another instance or identity than injection/stop.json, or a time beyond the clock error of its"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a roles read at the stop request"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"110"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['the roles were read at or after the stop']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a roles read before the baseline window"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"-5"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['the baseline and run windows leave part of the span from the roles read to the stop unobserved']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"collections short of the span from the roles read to the stop"#,
        edits: &[Edit::Set(r#"coverage.json"#, r#"records/s2.jsonl:to"#, r#"108"#), Edit::Set(r#"coverage.json"#, r#"records/s4.jsonl:from"#, r#"106"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['the collection of records/s2.jsonl spans [0, 108], short of the span from the roles read to the stop', 'the collection of records/s4.jsonl spans [106, 400], short of the span from the roles read to the stop']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a version between the roles read and the stop"#,
        edits: &[Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 107, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#), Edit::Insert(r#"records/s1.jsonl"#, r#""#, 1, r#"{"time": 108, "owner": "h1", "standby": null, "generation": 7, "volume": "vol-s1", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['shard s1 names owner h1 and standby None at 108, between the roles read and the stop or within the clock error of either', 'shard s4 names owner h2 and standby h3 at 107, between the roles read and the stop or within the clock error of either']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"versions within the clock error of the roles read or the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"5"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 101, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 2, r#"{"time": 115, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 3, r#"{"time": 116, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 100, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['shard s4 names owner h2 and standby h3 at 100, between the roles read and the stop or within the clock error of either', 'shard s4 names owner h2 and standby h3 at 101, between the roles read and the stop or within the clock error of either', 'shard s4 names owner h2 and standby h3 at 115, between the roles read and the stop or within the clock error of either']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a version that keeps the roles mark's owner and standby"#,
        edits: &[Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 107, "owner": "h2", "standby": "h1", "generation": 4, "volume": "vol-s4", "attempts": 2}"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"no stopped report"#,
        edits: &[Edit::Remove(r#"injection/stopped.json"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['injection/stopped.json shows no report of instance i-h1 stopped']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stopped report of another state"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"state"#, r#""running""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['injection/stopped.json shows no report of instance i-h1 stopped']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a control plane record of another identity"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"request:identity"#, r#""someone""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["the control plane's record of the stop request names another instance or identity than injection/stop.json, or a time beyond the clock error of its"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a control plane record of another instance"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"request:instance"#, r#""i-h2""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["the control plane's record of the stop request names another instance or identity than injection/stop.json, or a time beyond the clock error of its"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a control plane record at the clock error from the stop request"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"2"#), Edit::Set(r#"injection/stopped.json"#, r#"request:time"#, r#"112"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"a control plane record past the clock error from the stop request"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"2"#), Edit::Set(r#"injection/stopped.json"#, r#"request:time"#, r#"112.5"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["the control plane's record of the stop request names another instance or identity than injection/stop.json, or a time beyond the clock error of its"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a control plane record past the clock error before the stop request"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"2"#), Edit::Set(r#"injection/stopped.json"#, r#"request:time"#, r#"107.5"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["the control plane's record of the stop request names another instance or identity than injection/stop.json, or a time beyond the clock error of its"]"#),
            (r#"facts["shown"]"#, r#"False"#),
            (r#"facts["stop"]"#, r#"112"#),
        ],
    },
    Case {
        label: r#"a control plane record at the clock error before the stop request"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"2"#), Edit::Set(r#"injection/stopped.json"#, r#"request:time"#, r#"108"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"a control plane record at a decimal gap equal to the clock error"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"0.1"#), Edit::Set(r#"injection/stop.json"#, r#"time"#, r#"110.1"#), Edit::Set(r#"injection/stopped.json"#, r#"request:time"#, r#"110.2"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"a version at the stop request's time under no clock error"#,
        edits: &[Edit::Insert(r#"records/s1.jsonl"#, r#""#, 1, r#"{"time": 110, "owner": "h2", "standby": null, "generation": 7, "volume": "vol-s1", "attempts": 2}"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"a version at the roles read's time under no clock error"#,
        edits: &[Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 105, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 2, r#"{"time": 105, "owner": "h2", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"a stop request and a control plane record of one other instance"#,
        edits: &[Edit::Set(r#"injection/stop.json"#, r#"instance"#, r#""i-h2""#), Edit::Set(r#"injection/restoration.json"#, r#"instance"#, r#""i-h2""#), Edit::Set(r#"injection/stopped.json"#, r#"request:instance"#, r#""i-h2""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["no stop request of the target's instance i-h1 stands in injection/stop.json"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stopped report of another state and a record of another identity give the state's sentence"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"state"#, r#""running""#), Edit::Set(r#"injection/stopped.json"#, r#"request:identity"#, r#""someone""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['injection/stopped.json shows no report of instance i-h1 stopped']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a record of another identity and a report read at the run window's end give the record's sentence"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"request:identity"#, r#""someone""#), Edit::Set(r#"injection/stopped.json"#, r#"time"#, r#"400"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["the control plane's record of the stop request names another instance or identity than injection/stop.json, or a time beyond the clock error of its"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stopped report read before the stop request"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"time"#, r#"109"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["the report of the instance stopped was read at 109, outside [the stop, the run window's end)"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a stopped report read at the run window's end"#,
        edits: &[Edit::Set(r#"injection/stopped.json"#, r#"time"#, r#"400"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"["the report of the instance stopped was read at 400, outside [the stop, the run window's end)"]"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"a roles condition and a stop condition, in that order"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"shards:s4:standby"#, r#""h3""#), Edit::Set(r#"records/s4.jsonl"#, r#"0:standby"#, r#""h3""#), Edit::Remove(r#"injection/stopped.json"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['the target stands by for 0 shards, fewer than 1', 'injection/stopped.json shows no report of instance i-h1 stopped']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"the reach reads versions the cut drops"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"10"#), Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"112"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 107, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['shard s4 names owner h2 and standby h3 at 107, between the roles read and the stop or within the clock error of either']"#),
            (r#"facts["shown"]"#, r#"False"#),
            (r#"seen["records/s4.jsonl"]"#, r#"[{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]"#),
            (r#"shown(exact(seen["end"]))"#, r#"102"#),
        ],
    },
    Case {
        label: r#"each limit of the reach at equality"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"0"#), Edit::Set(r#"injection/stopped.json"#, r#"time"#, r#"110"#), Edit::Set(r#"coverage.json"#, r#"records/s5.jsonl:to"#, r#"110"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"[]"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"a records span that ends inside the clock error after the stop request"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"5"#), Edit::Set(r#"coverage.json"#, r#"records/s5.jsonl:to"#, r#"112"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['the collection of records/s5.jsonl spans [0, 112], short of the span from the roles read to the stop, widened by the clock error']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"shards out of name order give the reach's sentences in the package's order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"shards"#, r#"["s5", "s4", "s3", "s2", "s1"]"#), Edit::Set(r#"coverage.json"#, r#"records/s2.jsonl:to"#, r#"108"#), Edit::Set(r#"coverage.json"#, r#"records/s4.jsonl:from"#, r#"106"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['the collection of records/s4.jsonl spans [106, 400], short of the span from the roles read to the stop', 'the collection of records/s2.jsonl spans [0, 108], short of the span from the roles read to the stop']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
    Case {
        label: r#"shards out of name order give coverage sentences, then version sentences, in the package's order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"shards"#, r#"["s5", "s4", "s3", "s2", "s1"]"#), Edit::Set(r#"coverage.json"#, r#"records/s2.jsonl:to"#, r#"108"#), Edit::Set(r#"coverage.json"#, r#"records/s4.jsonl:from"#, r#"106"#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 107, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#), Edit::Insert(r#"records/s1.jsonl"#, r#""#, 1, r#"{"time": 108, "owner": "h1", "standby": null, "generation": 7, "volume": "vol-s1", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"unmet"#, r#"['the collection of records/s4.jsonl spans [106, 400], short of the span from the roles read to the stop', 'the collection of records/s2.jsonl spans [0, 108], short of the span from the roles read to the stop', 'shard s4 names owner h2 and standby h3 at 107, between the roles read and the stop or within the clock error of either', 'shard s1 names owner h1 and standby None at 108, between the roles read and the stop or within the clock error of either']"#),
            (r#"facts["shown"]"#, r#"False"#),
        ],
    },
];

#[rustfmt::skip]
const REFUSAL: &[Case] = &[
    Case {
        label: r#"a roles mark with another package digest"#,
        edits: &[Edit::Set(r#"package.json"#, r#"note"#, r#""another note""#), Edit::Keep(Stale::Digest)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"package.json differs from the digest in injection/roles.json"#),
        ],
    },
    Case {
        label: r#"an owned shard with no witness key"#,
        edits: &[Edit::Remove(r#"package.json"#, r#"witness:2"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"owned shards ['s3'] have no witness key"#),
        ],
    },
    Case {
        label: r#"a witness key on a shard the target did not own"#,
        edits: &[Edit::Insert(r#"package.json"#, r#"witness"#, 3, r#"{"key": "img/k4", "shard": "s4", "sha256": "4444444444444444444444444444444444444444444444444444444444444444"}"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"witness keys name shards ['s4'] the target did not own"#),
        ],
    },
    Case {
        label: r#"a witness key on a shard the target did not own, under an unmet reach"#,
        edits: &[Edit::Insert(r#"package.json"#, r#"witness"#, 3, r#"{"key": "img/k4", "shard": "s4", "sha256": "4444444444444444444444444444444444444444444444444444444444444444"}"#), Edit::Remove(r#"injection/stopped.json"#, r#""#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"<no refusal>"#),
            (r#"unmet"#, r#"['injection/stopped.json shows no report of instance i-h1 stopped']"#),
            (r#"facts["owned"]"#, r#"['s1', 's2', 's3']"#),
        ],
    },
    Case {
        label: r#"a witness key on a shard the target did not own, under a reach whose roles condition alone is unmet"#,
        edits: &[Edit::Insert(r#"package.json"#, r#"witness"#, 3, r#"{"key": "img/k4", "shard": "s4", "sha256": "4444444444444444444444444444444444444444444444444444444444444444"}"#), Edit::Set(r#"injection/roles.json"#, r#"standbys:h3:host_report"#, r#""impaired""#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"<no refusal>"#),
            (r#"unmet"#, r#"['standby host h3 of s2 reads running and impaired']"#),
            (r#"facts["shown"]"#, r#"True"#),
        ],
    },
    Case {
        label: r#"owned shards with no witness key stand in the package's order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"shards"#, r#"["s5", "s4", "s3", "s2", "s1"]"#), Edit::Remove(r#"package.json"#, r#"witness:2"#), Edit::Remove(r#"package.json"#, r#"witness:0"#), Edit::Remove(r#"witness.jsonl"#, r#"4"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Remove(r#"witness.jsonl"#, r#"1"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"owned shards ['s3', 's1'] have no witness key"#),
        ],
    },
    Case {
        label: r#"a shard the mark gives to the successor, whose last version before the stop names the target"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s4.jsonl"#, r#"0:owner"#, r#""h1""#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 113, "owner": "h2", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"owned shards ['s4'] have no witness key"#),
        ],
    },
    Case {
        label: r#"the same shard with a witness key, under the reach a roles read after the stop leaves unmet"#,
        edits: &[Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s4.jsonl"#, r#"0:owner"#, r#""h1""#), Edit::Insert(r#"records/s4.jsonl"#, r#""#, 1, r#"{"time": 113, "owner": "h2", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#), Edit::Insert(r#"package.json"#, r#"witness"#, 3, r#"{"key": "img/k4", "shard": "s4", "sha256": "4444444444444444444444444444444444444444444444444444444444444444"}"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"<no refusal>"#),
            (r#"unmet"#, r#"['the roles were read at or after the stop']"#),
            (r#"facts["owned"]"#, r#"['s1', 's2', 's3']"#),
        ],
    },
    Case {
        label: r#"a shard the mark gives to the target, with another owner within the clock error of the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"5"#), Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Remove(r#"package.json"#, r#"witness:2"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Set(r#"records/s3.jsonl"#, r#"1:time"#, r#"114"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"<no refusal>"#),
            (r#"facts["owned"]"#, r#"['s1', 's2', 's3']"#),
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}, {'time': 114, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}], [{'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"a shard the mark gives to the target, with another owner surely after the stop"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"5"#), Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Remove(r#"package.json"#, r#"witness:2"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Set(r#"records/s3.jsonl"#, r#"1:time"#, r#"118"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"owned shards ['s3'] have no witness key"#),
        ],
    },
    Case {
        label: r#"a stale digest and a refused budget give the digest"#,
        edits: &[Edit::Set(r#"package.json"#, r#"note"#, r#""another note""#), Edit::Keep(Stale::Digest)],
        budgets: &[(r#"origin-load:value"#, Some(r#"0"#))],
        said: &[
            (r#"refusal"#, r#"package.json differs from the digest in injection/roles.json"#),
        ],
    },
    Case {
        label: r#"a refused budget and an owned shard with no witness key give the budget"#,
        edits: &[Edit::Remove(r#"package.json"#, r#"witness:2"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#)],
        budgets: &[(r#"origin-load:value"#, Some(r#"0"#))],
        said: &[
            (r#"refusal"#, r#"the catalog holds no budget origin-load with a null or positive value"#),
        ],
    },
    Case {
        label: r#"an owned shard with no witness key and a key on another shard give the owned shard"#,
        edits: &[Edit::Remove(r#"package.json"#, r#"witness:2"#), Edit::Remove(r#"witness.jsonl"#, r#"3"#), Edit::Insert(r#"package.json"#, r#"witness"#, 2, r#"{"key": "img/k4", "shard": "s4", "sha256": "4444444444444444444444444444444444444444444444444444444444444444"}"#)],
        budgets: &[],
        said: &[
            (r#"refusal"#, r#"owned shards ['s3'] have no witness key"#),
        ],
    },
];

#[rustfmt::skip]
const WRITE: &[Case] = &[
    Case {
        label: r#"a version at the roles read's time, and one naming the target after it, start no takeover write"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"5"#), Edit::Insert(r#"records/s1.jsonl"#, r#""#, 1, r#"{"time": 105, "owner": "h2", "standby": null, "generation": 7, "volume": "vol-s1", "attempts": 2}"#), Edit::Insert(r#"records/s1.jsonl"#, r#""#, 2, r#"{"time": 108, "owner": "h1", "standby": "h2", "generation": 7, "volume": "vol-s1", "attempts": 1}"#)],
        budgets: &[],
        said: &[
            (r#"facts["write"]"#, r#"{'s1': [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], 's2': [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}], 's3': [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]}"#),
        ],
    },
    Case {
        label: r#"a version within the clock error after the roles read starts the takeover write"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"5"#), Edit::Insert(r#"records/s1.jsonl"#, r#""#, 1, r#"{"time": 107, "owner": "h2", "standby": null, "generation": 7, "volume": "vol-s1", "attempts": 2}"#)],
        budgets: &[],
        said: &[
            (r#"facts["write"]"#, r#"{'s1': [{'time': 107, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], 's2': [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}], 's3': [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]}"#),
        ],
    },
    Case {
        label: r#"a version within the clock error before the roles read, behind the version it names"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"5"#), Edit::Insert(r#"records/s1.jsonl"#, r#""#, 1, r#"{"time": 103, "owner": "h2", "standby": null, "generation": 7, "volume": "vol-s1", "attempts": 2}"#)],
        budgets: &[],
        said: &[
            (r#"facts["write"]"#, r#"{'s1': [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], 's2': [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}], 's3': [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]}"#),
            (r#"facts["history"]"#, r#"{'s1': ([{'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}], [{'time': 103, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
        ],
    },
    Case {
        label: r#"the takeover write reads the cut evidence"#,
        edits: &[Edit::Set(r#"injection/restoration.json"#, r#"time"#, r#"128"#)],
        budgets: &[],
        said: &[
            (r#"facts["write"]"#, r#"{'s1': [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], 's2': [], 's3': []}"#),
            (r#"shown(exact(seen["end"]))"#, r#"128"#),
            (r#"seen["activations.jsonl"]"#, r#"[{'host': 'h1', 'activations': [{'shard': 's1', 'generation': 7, 'attempt': 2, 'time': 10}, {'shard': 's2', 'generation': 4, 'attempt': 4, 'time': 11}, {'shard': 's3', 'generation': 9, 'attempt': 2, 'time': 12}]}, {'host': 'h2', 'activations': [{'shard': 's4', 'generation': 3, 'attempt': 2, 'time': 5}, {'shard': 's1', 'generation': 7, 'attempt': 4, 'time': 125}]}, {'host': 'h3', 'activations': [{'shard': 's5', 'generation': 5, 'attempt': 2, 'time': 6}]}, {'host': 'h4', 'activations': []}]"#),
        ],
    },
    Case {
        label: r#"an owned shard with no version after the roles read has an empty takeover write"#,
        edits: &[Edit::Set(r#"records/s3.jsonl"#, r#""#, r#"[{"time": 50, "owner": "h1", "standby": "h2", "generation": 9, "volume": "vol-s3", "attempts": 1}]"#)],
        budgets: &[],
        said: &[
            (r#"facts["write"]"#, r#"{'s1': [{'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], 's2': [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}], 's3': []}"#),
        ],
    },
];

#[rustfmt::skip]
const PLACED: &[Case] = &[
    Case {
        label: r#"a finding on the last reference leaves the first unread"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s1.jsonl"#, r#"2:generation"#, r#"8"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}], [{'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 8, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"placed(facts, generation)"#, r#"(['s1 reads generation 8 at 150, not 7'], [])"#),
        ],
    },
    Case {
        label: r#"findings on the last reference and on the first"#,
        edits: &[Edit::Set(r#"package.json"#, r#"clock_error_seconds"#, r#"15"#), Edit::Set(r#"injection/roles.json"#, r#"time"#, r#"115"#), Edit::Set(r#"records/s1.jsonl"#, r#"1:generation"#, r#"8"#), Edit::Set(r#"records/s1.jsonl"#, r#"2:generation"#, r#"8"#), Edit::Set(r#"records/s4.jsonl"#, r#"1:generation"#, r#"4"#)],
        budgets: &[],
        said: &[
            (r#"facts["history"]"#, r#"{'s1': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 8, 'volume': 'vol-s1', 'attempts': 2}], [{'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 8, 'volume': 'vol-s1', 'attempts': 2}]), 's2': ([{'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}], [{'time': 130, 'owner': 'h3', 'standby': None, 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}, {'time': 160, 'owner': 'h3', 'standby': 'h4', 'generation': 4, 'volume': 'vol-s2', 'attempts': 3}]), 's3': ([{'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}], [{'time': 128, 'owner': 'h2', 'standby': None, 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}, {'time': 170, 'owner': 'h2', 'standby': 'h3', 'generation': 9, 'volume': 'vol-s3', 'attempts': 2}]), 's4': ([{'time': 50, 'owner': 'h2', 'standby': 'h1', 'generation': 3, 'volume': 'vol-s4', 'attempts': 1}], [{'time': 180, 'owner': 'h2', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s4', 'attempts': 1}]), 's5': ([{'time': 50, 'owner': 'h3', 'standby': 'h4', 'generation': 5, 'volume': 'vol-s5', 'attempts': 1}], [])}"#),
            (r#"placed(facts, generation)"#, r#"(['s4 reads generation 4 at 180, not 3'], ['s1 reads generation 8 at 125, not 7, if the stop precedes each version of s1 within the clock error of it', 's1 reads generation 8 at 150, not 7, if the stop precedes each version of s1 within the clock error of it'])"#),
        ],
    },
    Case {
        label: r#"findings on two shards listed out of name order stand in the package's order"#,
        edits: &[Edit::Set(r#"package.json"#, r#"shards"#, r#"["s5", "s4", "s3", "s2", "s1"]"#), Edit::Set(r#"records/s1.jsonl"#, r#"2:generation"#, r#"8"#), Edit::Set(r#"records/s2.jsonl"#, r#"2:generation"#, r#"5"#)],
        budgets: &[],
        said: &[
            (r#"placed(facts, generation)"#, r#"(['s2 reads generation 5 at 160, not 4', 's1 reads generation 8 at 150, not 7'], [])"#),
        ],
    },
];
