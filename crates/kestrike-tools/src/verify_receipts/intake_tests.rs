//! Each test writes a register under a scratch checkout and answers the lookups from fixed lists.

use std::fs;

use super::fault::Fault;
use super::intake::{FIX_STATES, Lookups, RETIRED_FIX_MEMBER, intake_judgment};
use super::rows::Target;
use super::test_support::{ROOM, no_room, wide};
use crate::heap::{limited, refusals};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const CATALOG: &str = r#"{"records": [
    {"id": "held", "property": "p", "transition": "t", "invariant": "i", "job": "workspace",
     "tests": ["t"], "controls": [], "reference": "r"},
    {"id": "shapeless"}]}"#;

#[derive(Default)]
struct Fixed {
    asked: Vec<String>,
    unreadable: bool,
}

impl Fixed {
    fn answer(&mut self, question: String, holds: bool) -> Result<bool, Fault> {
        self.asked.push(question);
        if self.unreadable {
            return Err(Fault::new("Crash", "unreadable narrate/rules.rs"));
        }
        Ok(holds)
    }
}

impl Lookups for Fixed {
    fn is_rule_text(&mut self, text: &Text) -> Result<bool, Fault> {
        self.answer(
            format!("rule {text}"),
            *text == "a write is acknowledged once",
        )
    }

    fn is_history_name(&mut self, name: &Text) -> Result<bool, Fault> {
        let listed = ["torn write", "clean write", "late ack"];
        self.answer(
            format!("history {name}"),
            listed.iter().any(|history| *name == *history),
        )
    }

    fn model_gap(&mut self, model: &Value, name: &Text) -> Result<Option<Text>, Fault> {
        let held = *model == Value::String("tla/Cache.tla".into()) && *name == "TypeOK";
        let gap = format!(
            "{} is no invariant of the model {}",
            name.repr(),
            json::line(model)
        );
        let held = self.answer(format!("model {name}"), held)?;
        Ok((!held).then(|| gap.into()))
    }

    fn regression_gap(&mut self, target: &Target, test: &Value) -> Result<Option<Text>, Fault> {
        let file = target
            .file
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let held = *test == Value::String("cases::holds".into());
        let gap = format!(
            "fix.regression {file} declares no #[test] fn {}",
            json::line(test)
        );
        let held = self.answer(format!("test {}", json::line(test)), held)?;
        Ok((!held).then(|| gap.into()))
    }
}

struct Judged {
    refused: Vec<(String, String)>,
    extra: String,
    asked: Vec<String>,
}

fn judged(rows: &[(&str, &str)]) -> Judged {
    let scratch = Scratch::new("intake");
    let register = scratch.0.join("verification/intake");
    for (name, text) in rows {
        let path = register.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::create_dir_all(&register).unwrap();
    for file in [
        "crates/tools/Cargo.toml",
        "crates/tools/src/lib.rs",
        "crates/tools/src/cases.rs",
    ] {
        let path = scratch.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let mut lookups = Fixed::default();
    let catalog = json::parse(CATALOG).unwrap();
    let (refusals, extra, _) =
        intake_judgment(&scratch.0, &catalog, &register, &[], &mut lookups).unwrap();
    let refused = refusals
        .iter()
        .map(|refusal| {
            assert_eq!(refusal.code, "intake");
            let Value::String(record) = &refusal.record else {
                panic!("a text, not {:?}", refusal.record);
            };
            (record.to_string(), refusal.reason.to_string())
        })
        .collect();
    Judged {
        refused,
        extra: json::line_sorted(&Value::Object(extra)),
        asked: lookups.asked,
    }
}

fn reasons(judged: &Judged, record: &str) -> Vec<String> {
    judged
        .refused
        .iter()
        .filter(|(name, _)| name == record)
        .map(|(_, reason)| reason.clone())
        .collect()
}

fn whole(extra: &str) -> String {
    format!(
        r#""site": {{"path": "src/lib.rs", "function": "read"}}, "fix": {{"state": "merged"}}, "class": "safety bug", "property": {{"text": "a read returns the last write", "pointer": "held", "place": "obligation"}}{extra}"#
    )
}

fn escape(id: &str, extra: &str) -> String {
    format!(r#"{{"id": "{id}", "kind": "escape", {}}}"#, whole(extra))
}

fn tally() -> String {
    format!(
        r#"{{"build": "{DIGEST}", "history": {{"name": "torn write", "runs": "1..40", "missed": 0}}, "controls": [{{"name": "clean write", "runs": 40, "missed": 0}}]}}"#
    )
}

#[test]
fn an_open_row_is_listed_and_admitted() {
    let closed = format!(
        r#", "cause": "workload", "evidence": {{"steps": "s", "sweep": "{DIGEST}"}}, "catch": {{"history": "torn write", "control": "clean write", "rule": "a write is acknowledged once", "tally": {}}}"#,
        tally()
    );
    let judged = judged(&[
        ("bare.json", &escape("bare", "")),
        ("caught.json", &escape("caught", &closed)),
        (
            "caused.json",
            &escape(
                "caused",
                r#", "cause": "environment", "evidence": {"gap": "g", "standing_check": "c"}"#,
            ),
        ),
        (
            "split.json",
            r#"{"id": "split", "kind": "disagreement", "sources": ["spec", "code"]}"#,
        ),
        (
            "told.json",
            r#"{"id": "told", "kind": "incident", "property_action": {"action": "none", "reason": "no property changed"}}"#,
        ),
        (
            "exclusions/waiver.json",
            r#"{"id": "waiver", "reason": "why", "covers": ["gone", "gone", 3]}"#,
        ),
    ]);
    assert_eq!(
        judged.refused,
        [
            ("exclusions/waiver", "covers 'gone' more than once"),
            (
                "exclusions/waiver",
                "covers 'gone', which is no escape row naming waiver"
            ),
            (
                "exclusions/waiver",
                "covers 'gone', which is no escape row naming waiver"
            ),
            (
                "exclusions/waiver",
                "covers 3, which is no escape row naming waiver"
            )
        ]
        .map(|(record, reason)| (record.to_owned(), reason.to_owned()))
    );
    assert_eq!(
        judged.extra,
        r#"{"intake": {"contract-change": 0, "disagreement": 1, "escape": 3, "exclusion": 1, "incident": 1}, "open_disagreements": [{"id": "split", "sources": ["spec", "code"]}], "open_escapes": [{"id": "bare", "lacks": ["cause", "evidence", "catch or exclusion"]}, {"id": "caused", "lacks": ["catch or exclusion"]}], "open_exclusions": [{"covers": 1, "id": "waiver"}]}"#
    );
}

#[test]
fn a_row_is_refused_under_its_file_s_name_for_its_id_its_kind_and_its_fields() {
    let judged = judged(&[
        (
            "renamed.json",
            r#"{"id": "other", "kind": "rumour", "class": 3}"#,
        ),
        (
            "thin.json",
            r#"{"id": "thin", "kind": "escape", "class": "nuisance", "evidence": {}, "exclusion": "absent"}"#,
        ),
        ("told.json", r#"{"id": "told", "kind": "contract-change"}"#),
        (
            "blank.json",
            r#"{"id": "blank", "kind": "contract-change", "changed": " \t", "property_action": {"action": "none", "reason": "a wording"}}"#,
        ),
        (
            "listed.json",
            r#"{"id": "listed", "kind": "contract-change", "changed": ["held"], "property_action": {"action": "none", "reason": "a wording"}}"#,
        ),
        (
            "stated.json",
            r#"{"id": "stated", "kind": "contract-change", "changed": "the invariant of held gains a clause", "property_action": {"action": "none", "reason": "a wording"}}"#,
        ),
        (
            "event.json",
            r#"{"id": "event", "kind": "incident", "property_action": {"action": "none", "reason": "no property changed"}}"#,
        ),
    ]);
    assert_eq!(
        reasons(&judged, "renamed"),
        [
            "id 'other' differs from its file name",
            "kind 'rumour' is none of escape, incident, contract-change, disagreement"
        ]
    );
    assert_eq!(
        reasons(&judged, "thin"),
        [
            "lacks property",
            "lacks site",
            "lacks fix",
            "class 'nuisance' is none of safety bug, correctness bug",
            "holds evidence and no cause",
            "holds exclusion and no cause",
            "exclusion 'absent' names no file under verification/intake/exclusions/"
        ]
    );
    assert_eq!(
        reasons(&judged, "told"),
        ["lacks property_action", "lacks changed"]
    );
    for row in ["blank", "listed"] {
        assert_eq!(
            reasons(&judged, row),
            ["changed is no nonblank text"],
            "{row}"
        );
    }
    for row in ["stated", "event"] {
        assert_eq!(
            reasons(&judged, row),
            Vec::<String>::new(),
            "{row}: a contract change that states what changed and an incident pass"
        );
    }
    assert!(
        judged.extra.contains(r#""open_escapes": []"#),
        "{}",
        judged.extra
    );
}

#[test]
fn a_pointer_resolves_against_its_place() {
    let action = |place: &str, reference: &str| {
        format!(
            r#"{{"kind": "incident", "property_action": {{"action": "added", "place": "{place}", "reference": "{reference}", "model": "tla/Cache.tla"}}}}"#
        )
    };
    let judged = judged(&[
        ("a.json", &action("obligation", "held")),
        ("b.json", &action("obligation", "shapeless")),
        ("c.json", &action("rule", "a write is acknowledged once")),
        ("d.json", &action("rule", "a write is lost")),
        ("e.json", &action("model", "TypeOK")),
        ("f.json", &action("model", "Absent")),
        ("g.json", &action("spec", "held")),
        (
            "h.json",
            &escape("h", "").replace(
                r#""pointer": "held", "place": "obligation""#,
                r#""pointer": "TypeOK", "place": "model", "model": "quint/cache.qnt""#,
            ),
        ),
    ]);
    let gaps: Vec<String> = judged
        .refused
        .iter()
        .filter(|(_, reason)| !reason.starts_with("id "))
        .map(|(record, reason)| format!("{record}: {reason}"))
        .collect();
    assert_eq!(
        gaps,
        [
            "b: property_action added 'shapeless' is no record id of verification/obligations.json",
            "d: property_action added 'a write is lost' is no rule text of narrate/rules.rs",
            "f: property_action added 'Absent' is no invariant of the model \"tla/Cache.tla\"",
            "g: property_action is neither none with a reason nor added with a reference and a place among obligation, rule, model",
            "h: property 'TypeOK' is no invariant of the model \"quint/cache.qnt\"",
        ]
    );
}

#[test]
fn a_catch_names_quoted_histories_a_rule_and_a_tally_of_each() {
    let caught = |members: &str| {
        let cause =
            format!(r#", "cause": "workload", "evidence": {{"steps": "s", "sweep": "{DIGEST}"}}"#);
        escape("row", &format!(r#"{cause}, "catch": {{{members}}}"#))
    };
    let gaps = |members: &str| reasons(&judged(&[("row.json", &caught(members))]), "row");
    let rule = r#""rule": "a write is acknowledged once""#;
    let tallied = format!(r#""tally": {}"#, tally());
    let whole = format!(r#""history": "torn write", "control": "clean write", {rule}, {tallied}"#);
    assert!(gaps(&whole).is_empty());
    assert_eq!(
        gaps(r#""site": " ""#),
        [
            "catch lacks history",
            "catch lacks rule",
            "catch lacks tally",
            "catch.site is no nonblank text"
        ]
    );
    assert_eq!(
        gaps(&format!(
            r#""history": "unheard", "control": 5, "rule": "a write is lost", {tallied}"#
        )),
        [
            "catch.history 'unheard' is no quoted history name in the history sources",
            "catch.control 5 is no quoted history name in the history sources",
            "catch.rule 'a write is lost' is no rule text of narrate/rules.rs"
        ]
    );
    assert_eq!(
        gaps(&format!(
            r#""history": "late ack", "control": "late ack", {rule}, {tallied}"#
        )),
        [
            "catch.control 'late ack' repeats catch.history",
            "catch.tally holds no entry named for catch.history 'late ack' with its own runs and missed: a catch with a control tallies its history under history and each control in controls",
            "catch.tally holds no entry named for catch.control 'late ack' with its own runs and missed: a catch with a control tallies its history under history and each control in controls"
        ]
    );
    let also = |entries: &str| {
        gaps(&format!(
            r#"{whole}, "site": "world.rs", "also": {entries}"#
        ))
    };
    assert_eq!(also("[]"), ["catch.also is no nonempty list"]);
    assert_eq!(
        gaps(&format!(r#"{whole}, "also": "late ack""#)),
        [
            "catch lacks site: a catch with further histories names its own site",
            "catch.also is no nonempty list"
        ]
    );
    let further = format!(
        r#"[{{"history": "late ack", "site": "s", {tallied}}}, 4, {{"history": "clean write", "site": ""}}, {{"history": "late ack", "site": "s", "tally": {{}}}}]"#
    );
    assert_eq!(
        also(&further),
        [
            "catch.also[1] is no object",
            "catch.also[2] lacks tally",
            "catch.also[2].history 'clean write' repeats a history of the catch",
            "catch.also[2].site is no nonblank text",
            "catch.also[3].history 'late ack' repeats a history of the catch",
            "catch.also[3].tally is empty"
        ]
    );
}

#[test]
fn a_fix_s_regression_names_a_target_and_each_test_once() {
    let fixed = |fix: &str| {
        let row = escape("row", "").replace(r#"{"state": "merged"}"#, fix);
        let judged = judged(&[("row.json", &row)]);
        (reasons(&judged, "row"), judged.asked)
    };
    let gaps = |fix: &str| fixed(fix).0;
    assert_eq!(
        gaps(r#"{"state": "pending"}"#),
        ["fix needs a state among merged, not-delivered"]
    );
    let retired = "fix holds pull_request, a member no fix carries: the state alone says whether the fix merged";
    for state in FIX_STATES {
        let plain = gaps(&format!(r#"{{"state": "{state}"}}"#));
        assert!(!plain.iter().any(|gap| gap == retired), "{state}");
        let numbered = gaps(&format!(
            r#"{{"state": "{state}", "{RETIRED_FIX_MEMBER}": 7}}"#
        ));
        let others: Vec<_> = numbered
            .iter()
            .filter(|gap| *gap != retired)
            .cloned()
            .collect();
        assert_eq!(numbered.len(), plain.len() + 1, "{state}: {numbered:?}");
        assert_eq!(others, plain, "{state}");
    }
    let regression = |path: &str, tests: &str| {
        format!(r#"{{"state": "merged", "regression": {{"path": "{path}", "tests": {tests}}}}}"#)
    };
    assert_eq!(
        gaps(&regression("crates/tools/src/cases.rs", "[]")),
        ["fix.regression needs a path and its tests"]
    );
    let (unplaced, asked) = fixed(&regression(
        "crates/tools/benches/cases.rs",
        r#"["cases::holds"]"#,
    ));
    assert_eq!(
        unplaced,
        [
            "fix.regression 'crates/tools/benches/cases.rs' is no Rust source of a crate's src or tests"
        ]
    );
    assert!(asked.is_empty(), "{asked:?}");
    let (listed, asked) = fixed(&regression(
        "crates/tools/src/cases.rs",
        r#"["cases::holds", "cases::gone", "cases::holds", "cases::gone"]"#,
    ));
    assert_eq!(
        listed,
        [
            "fix.regression lists the test 'cases::gone' more than once",
            "fix.regression lists the test 'cases::holds' more than once",
            "fix.regression cases.rs declares no #[test] fn \"cases::gone\""
        ]
    );
    assert_eq!(asked.len(), 4);
}

#[test]
fn a_lookup_is_asked_only_for_a_row_that_reaches_it_and_its_fault_ends_the_judgment() {
    let rows = [
        (
            "split.json",
            r#"{"id": "split", "kind": "disagreement", "sources": ["spec", "code"]}"#.to_owned(),
        ),
        (
            "bare.json",
            escape("bare", r#", "catch": {"history": " ", "rule": 4}"#),
        ),
    ];
    let rows: Vec<(&str, &str)> = rows
        .iter()
        .map(|(name, row)| (*name, row.as_str()))
        .collect();
    assert!(judged(&rows).asked.is_empty());

    let scratch = Scratch::new("intake-fault");
    let register = scratch.0.join("intake");
    fs::create_dir(&register).unwrap();
    let row = escape(
        "row",
        r#", "catch": {"rule": "a write is acknowledged once"}"#,
    );
    fs::write(register.join("row.json"), row).unwrap();
    let mut lookups = Fixed {
        unreadable: true,
        ..Fixed::default()
    };
    let catalog = json::parse(CATALOG).unwrap();
    let fault = match intake_judgment(&scratch.0, &catalog, &register, &[], &mut lookups) {
        Ok((refusals, _, _)) => panic!("{} refusals", refusals.len()),
        Err(fault) => fault.to_string(),
    };
    assert_eq!(fault, "Crash: unreadable narrate/rules.rs");
    assert_eq!(lookups.asked, ["rule a write is acknowledged once"]);
    let fault = match intake_judgment(&scratch.0, &Value::Null, &register, &[], &mut lookups) {
        Ok((refusals, _, _)) => panic!("{} refusals", refusals.len()),
        Err(fault) => fault.to_string(),
    };
    assert_eq!(
        fault,
        "AttributeError: 'NoneType' object has no attribute 'get'"
    );
}

/// A valid row whose parse finds no room is a fault of the register's read, which the judgment
/// passes on, and no refused row: the read ended before it told what the file holds. Under the
/// thread's limit the reader is refused the one reservation of the row's wide array, and the
/// fault names the entry and that reservation; with the limit lifted the same row is read and
/// refused for nothing. The control is a row that is no JSON ahead of its wide array: it is
/// refused as no JSON object under the limit, on no refused request, and without it.
#[test]
fn a_row_whose_parse_finds_no_room_ends_the_judgment_as_a_fault_and_refuses_no_row() {
    let scratch = Scratch::new("intake-no-room");
    let register = scratch.0.join("intake");
    fs::create_dir(&register).unwrap();
    let row = |first: &str| {
        format!(
            r#"{{"id": "wide", "kind": "disagreement", "sources": ["spec", "code"], "samples": {}}}"#,
            wide(first, "0")
        )
    };
    let catalog = json::parse(CATALOG).unwrap();
    let judge = || {
        let judged = intake_judgment(&scratch.0, &catalog, &register, &[], &mut Fixed::default());
        let said = |(refusals, _, _): (Vec<_>, _, _)| -> Vec<String> {
            let reason = |refusal: &super::report::Refusal| refusal.reason.to_string();
            refusals.iter().map(reason).collect()
        };
        judged.map(said).map_err(|fault| fault.to_string())
    };

    fs::write(register.join("wide.json"), row("0")).unwrap();
    let fault = format!(
        "Crash: unreadable register entry wide.json: {}",
        no_room(&row("0"))
    );
    assert_eq!(refusals(|| limited(ROOM, judge)), (Err(fault), 1));
    assert_eq!(judge(), Ok(Vec::new()));

    fs::write(register.join("wide.json"), row("NaN")).unwrap();
    let refusal = "wide.json is no JSON object: holds NaN, which is no JSON value".to_owned();
    let refused = Ok(vec![refusal]);
    assert_eq!(refusals(|| limited(ROOM, judge)), (refused.clone(), 0));
    assert_eq!(judge(), refused);
}

#[test]
fn the_contract_comparison_credits_the_rows_this_judgment_admitted_and_no_row_of_a_later_register()
{
    use std::ffi::OsStr;

    use super::contract::contract_command;
    use super::register::Files;
    use crate::measurement_frame::tracked_tree::{commit, environ, repository};
    let catalog = |invariant: &str| {
        format!(
            r#"{{"records": [{{"id": "moved", "property": "p", "transition": "t", "invariant": "{invariant}", "job": "workspace", "tests": ["t"], "controls": [], "reference": "r"}}]}}"#
        )
    };
    let scratch = repository(
        "intake-one-read",
        &[("verification/obligations.json", catalog("two").as_bytes())],
    );
    let top = &scratch.0;
    let base = commit(top, "base");
    let head = json::parse(&catalog("TWO")).unwrap();
    let register = top.join("verification/intake");
    fs::create_dir_all(&register).unwrap();
    let row = |id: &str| {
        format!(
            r#"{{"id": "{id}", "kind": "contract-change", "changed": "moved: reworded", "property_action": {{"action": "none", "reason": "the wording alone changed"}}}}"#
        )
    };
    let judge = || {
        let (refusals, _, rows) =
            intake_judgment(top, &head, &register, &[], &mut Fixed::default()).unwrap();
        let refused: Vec<String> = refusals
            .iter()
            .map(|refusal| format!("{}: {}", json::line(&refusal.record), refusal.reason))
            .collect();
        (refused, rows)
    };
    let compare = |rows: &Files| {
        let base = Some(OsStr::new(&base));
        let compared = contract_command(top, &head, base, &environ(), &[], rows).unwrap();
        let refused: Vec<String> = compared
            .refusals
            .iter()
            .map(|refusal| format!("{}: {}", refusal.code, json::line(&refusal.record)))
            .collect();
        (refused, json::line(&Value::Object(compared.extra)))
    };
    let changes = |rows: &str| {
        format!(
            r#"{{"contract_base": "{base}", "contract_changes": [{{"record": "moved", "rows": [{rows}]}}]}}"#
        )
    };

    fs::write(register.join("seen.json"), row("seen")).unwrap();
    let (refused, rows) = judge();
    assert_eq!(
        refused,
        Vec::<String>::new(),
        "premise: the row is admitted"
    );
    fs::remove_file(register.join("seen.json")).unwrap();
    fs::write(register.join("unseen.json"), row("unseen")).unwrap();
    assert_eq!(
        compare(&rows),
        (Vec::new(), changes(r#""seen""#)),
        "the comparison credits the row the judgment read, with another row standing in the register"
    );

    fs::remove_file(register.join("unseen.json")).unwrap();
    fs::write(register.join("refused.json"), row("another")).unwrap();
    let (refused, rows) = judge();
    assert_eq!(
        refused,
        [r#""refused": id 'another' differs from its file name"#],
        "premise: the judgment refuses the row"
    );
    assert_eq!(
        compare(&rows),
        (vec![r#"contract-change: "moved""#.to_owned()], changes("")),
        "a row the judgment refused names no record"
    );

    fs::remove_file(register.join("refused.json")).unwrap();
    let gapped = r#"{"id": "gapped", "kind": "contract-change", "changed": "moved: reworded"}"#;
    fs::write(register.join("gapped.json"), gapped).unwrap();
    fs::write(register.join("valid.json"), row("valid")).unwrap();
    let (refused, rows) = judge();
    assert_eq!(
        refused,
        [r#""gapped": lacks property_action"#],
        "premise: the judgment refuses the row named as its file for its gap, and the valid row for nothing"
    );
    assert_eq!(
        compare(&rows),
        (Vec::new(), changes(r#""valid""#)),
        "a row refused for a gap names no record, and the valid row behind it names its record"
    );
}
