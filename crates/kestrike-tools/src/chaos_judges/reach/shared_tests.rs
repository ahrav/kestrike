use std::iter::Peekable;
use std::path::Path;
use std::slice::Iter;

use super::super::super::core::evidence_support::{Run, object, told, value};
use super::super::super::core::{INCOMPLETE, INVALID};
use super::super::sweep_support::{CONTROL, scenario, sweep};
use super::{
    COVERAGE, EXCUSED, MISSED, NO_PASS_RUNS, REACH_KEYS, ROWS, SCOPE, bounded, excused,
    excused_reached, missed_runs, names, quoted, reach_counts, reach_entries, sound,
};
use crate::json::{Text, Value};

fn read(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn supervisor(file: &str) -> String {
    read(&format!("crates/campaign-supervisor/src/{file}"))
}

fn between<'a>(source: &'a str, head: &str, close: &str) -> Result<&'a str, String> {
    let at = source
        .find(head)
        .ok_or_else(|| format!("the source declares no {}", head.trim()))?
        + head.len();
    let end = source[at..]
        .find(close)
        .ok_or_else(|| format!("{} does not close", head.trim()))?;
    Ok(&source[at..at + end])
}

#[derive(Debug, PartialEq)]
enum Token {
    Text(String),
    Number,
    Mark(char),
}

/// `tokens` skips whitespace and recognizes strings, numbers, and the marks `( ) [ ] , &`. It rejects
/// other characters outside a string, a comment's slash included.
fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            _ if letter.is_whitespace() => {}
            '(' | ')' | '[' | ']' | ',' | '&' => tokens.push(Token::Mark(letter)),
            '0'..='9' => {
                while letters
                    .next_if(|next| next.is_ascii_digit() || *next == '_')
                    .is_some()
                {}
                tokens.push(Token::Number);
            }
            '"' => {
                let mut text = String::new();
                loop {
                    match letters.next() {
                        Some('\\') => drop(letters.next()),
                        Some('"') => break,
                        Some(letter) => text.push(letter),
                        None => return Err("a string of the table does not close".to_owned()),
                    }
                }
                tokens.push(Token::Text(text));
            }
            _ => return Err(format!("the table holds `{letter}`, which no row holds")),
        }
    }
    Ok(tokens)
}

struct Cursor<'a>(Peekable<Iter<'a, Token>>);

impl Cursor<'_> {
    fn mark(&mut self, mark: char) -> Result<(), String> {
        match self.0.next() {
            Some(Token::Mark(found)) if *found == mark => Ok(()),
            other => Err(format!(
                "the table holds {other:?} where a row holds `{mark}`"
            )),
        }
    }

    fn closed(&mut self, close: char) -> Result<(), String> {
        self.0.next_if_eq(&&Token::Mark(','));
        self.mark(close)
    }

    fn text(&mut self) -> Result<String, String> {
        match self.0.next() {
            Some(Token::Text(text)) => Ok(text.clone()),
            other => Err(format!(
                "the table holds {other:?} where a row holds a name"
            )),
        }
    }

    /// `events` reads `&[("<event>", <number or reason>), ...]` and gives the events.
    fn events(&mut self) -> Result<Vec<String>, String> {
        self.mark('&')?;
        self.mark('[')?;
        let mut events = Vec::new();
        while self.0.next_if_eq(&&Token::Mark('(')).is_some() {
            events.push(self.text()?);
            self.mark(',')?;
            match self.0.next() {
                Some(Token::Number | Token::Text(_)) => {}
                other => return Err(format!("the table pairs an event with {other:?}")),
            }
            self.closed(')')?;
            self.mark(',')?;
        }
        self.mark(']')?;
        Ok(events)
    }
}

type Table = Vec<(String, Vec<String>, Vec<String>)>;

/// `table` reads each row of the supervisor's required-event table as its profile, its required events
/// and its excused events. It refuses an initializer that holds anything but rows and one that names a
/// profile twice.
fn table(source: &str) -> Result<Table, String> {
    let head = "\npub(super) const REQUIRED: &[MeasuredRow] = &[\n";
    let tokens = tokens(between(source, head, "\n];")?)?;
    let mut cursor = Cursor(tokens.iter().peekable());
    let mut rows = Table::new();
    while cursor.0.peek().is_some() {
        cursor.mark('(')?;
        let profile = cursor.text()?;
        cursor.mark(',')?;
        if cursor.0.next() != Some(&Token::Number) {
            return Err(format!("the table's row of {profile} holds no pass count"));
        }
        cursor.mark(',')?;
        let required = cursor.events()?;
        cursor.mark(',')?;
        let excused = cursor.events()?;
        cursor.closed(')')?;
        cursor.mark(',')?;
        if rows.iter().any(|(name, _, _)| *name == profile) {
            return Err(format!("the table repeats the profile {profile}"));
        }
        rows.push((profile, required, excused));
    }
    match rows.is_empty() {
        true => Err("the table holds no row".to_owned()),
        false => Ok(rows),
    }
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

fn strings(text: &str) -> Vec<String> {
    let tokens = tokens(text).expect("a list of strings");
    let text = |token| match token {
        Token::Text(text) => Some(text),
        _ => None,
    };
    tokens.into_iter().filter_map(text).collect()
}

const TABLE: &str = "campaign/seeds/required.rs";
const SEEDS: &str = "campaign/seeds.rs";

#[test]
fn the_excused_pairs_and_the_rows_are_those_of_the_supervisor_s_required_event_table() {
    let rows = table(&supervisor(TABLE)).expect("the table reads");
    let profiles: Vec<&str> = rows
        .iter()
        .map(|(profile, _, _)| profile.as_str())
        .collect();
    assert_eq!(profiles, ROWS);
    for ((profile, required, excused_events), (name, copy)) in rows.iter().zip(EXCUSED) {
        assert_eq!(profile, name);
        assert_eq!(excused_events, copy, "{profile}");
        assert_eq!(excused(profile), Some(copy), "{profile}");
        let all = [required.clone(), excused_events.clone()].concat();
        let counters = COVERAGE.iter().map(|event| (*event).to_owned()).collect();
        assert_eq!(sorted(all), sorted(counters), "{profile}");
    }
    assert_eq!(excused("cluster-other"), None);
}

#[test]
fn the_table_reader_refuses_a_table_it_cannot_read_whole() {
    let source = supervisor(TABLE);
    let read = table(&source).expect("the table reads");
    let head = "\npub(super) const REQUIRED: &[MeasuredRow] = &[\n";
    let body = between(&source, head, "\n];").expect("the initializer");
    let close = "\n    ),\n";
    let first = &body[..body.find(close).expect("a first row") + close.len()];
    let digit = first
        .find(|letter: char| letter.is_ascii_digit())
        .expect("a pass count");
    let spelled = format!("{}_{}", &first[..=digit], &first[digit + 1..]);
    assert_eq!(table(&source.replacen(first, &spelled, 1)), Ok(read));
    let refused = |edited: String, words: &str| {
        let error = table(&edited).expect_err(words);
        assert!(error.contains(words), "{error}");
    };
    let noted = format!("    // {}", first.trim_start().replace('\n', "\n    // "));
    refused(source.replacen(first, &noted, 1), "which no row holds");
    let twice = format!("{first}{first}");
    refused(source.replacen(first, &twice, 1), "repeats the profile");
    let renamed = source.replacen("const REQUIRED: ", "const OTHER: ", 1);
    refused(renamed, "declares no");
    let emptied = source.replacen(body, "", 1);
    refused(emptied, "holds no row");
}

#[test]
fn the_coverage_counters_are_those_of_the_supervisor_s_summary_in_its_order() {
    let source = supervisor("protocol/summary.rs");
    let declared = between(&source, "pub const COVERAGE: [&str; ", "];").expect("the counters");
    let (count, listed) = declared.split_once("] = [").expect("a length and a list");
    assert_eq!(count.parse(), Ok(COVERAGE.len()));
    assert_eq!(strings(listed), COVERAGE);
}

#[test]
fn the_missed_classes_and_the_no_pass_rule_are_the_supervisor_s() {
    let seeds = supervisor(SEEDS);
    let missed = between(&seeds, "\nconst MISSED: [&str; 2] = [", "];").expect("the classes");
    assert_eq!(strings(missed), MISSED);
    let floor = format!("const NO_PASS_RUNS: u64 = {NO_PASS_RUNS};");
    let declared = seeds
        .lines()
        .filter(|line| line.starts_with("const NO_PASS_RUNS: u64 = "));
    assert_eq!(declared.collect::<Vec<_>>(), [floor.as_str()]);
    let rule = between(&seeds, "fn unpassed(totals: &Totals) -> bool {", "\n}").expect("the rule");
    assert_eq!(
        rule.trim(),
        "!totals.control && totals.runs >= NO_PASS_RUNS && totals.pass == 0 && totals.caught == 0"
    );
    let project = read("chaos/project.yaml");
    let printed: Vec<&str> = project
        .lines()
        .filter(|line| line.contains("the no_pass floor of "))
        .collect();
    let stated = format!("the no_pass floor of {NO_PASS_RUNS} runs of a profile");
    assert!(
        matches!(printed[..], [line] if line.contains(&stated)),
        "{printed:?}"
    );
}

#[test]
fn the_gate_is_armed_at_the_ledger_row_s_floor_and_reads_an_absent_counter_as_unreached() {
    let required = supervisor(TABLE);
    let declared: Vec<&str> = required
        .lines()
        .filter_map(|line| line.strip_prefix("pub(super) const REQUIRED_PASSES: u64 = "))
        .collect();
    let [floor] = declared[..] else {
        panic!("the table declares {declared:?} as its floor");
    };
    let ledger = value(&read("chaos/ledger.json"));
    let rows = match super::member(&ledger, "invariants") {
        Value::Array(rows) => rows,
        other => panic!("{other:?} is no list of rows"),
    };
    let id = Value::String(Text::from("ks-required-events-reached"));
    let row = rows.iter().find(|row| *super::member(row, "id") == id);
    let row = row.expect("the ledger holds the required-event row");
    let stated = super::member(super::member(row, "threshold"), "min_covered_passes");
    assert_eq!(format!("{};", quoted(stated)), floor);
    let gate = between(&required, "pub(super) fn unreached(", "\n}").expect("the gate");
    let armed = "    if totals.control || totals.covered < REQUIRED_PASSES {\n        return Vec::new();\n    }\n";
    assert!(gate.contains(armed), "{gate}");
    assert!(
        gate.contains(".filter(|name| totals.never_reached(name))"),
        "{gate}"
    );
    let head = "fn never_reached(&self, name: &str) -> bool {";
    let seeds = supervisor(SEEDS);
    let absent = between(&seeds, head, "\n    }").expect("the reading of zero");
    assert_eq!(
        absent.trim(),
        "self.reached.get(name).is_none_or(|event| event.runs == 0)"
    );
}

#[test]
fn the_count_relations_a_sound_sweep_s_entries_keep_are_the_supervisor_s() {
    let seeds = supervisor(SEEDS);
    let head = "fn counts_agree(&self) -> bool {";
    let body = between(&seeds, head, "\n    }").expect("the relations");
    let relations: Vec<&str> = body.split_whitespace().collect();
    assert_eq!(
        relations.join(" "),
        "self.covered <= self.pass && self.pass <= self.runs && self.reached.values().all(|event| { \
         event.runs <= self.covered && event.runs <= event.total && event.total <= \
         event.runs.saturating_mul(u64::from(u32::MAX)) })"
    );
}

#[test]
fn the_scope_sentence_is_the_project_file_s_line_and_the_readiness_claim_s() {
    let line = format!("  - {SCOPE}");
    assert!(
        read("chaos/project.yaml")
            .lines()
            .any(|found| found == line)
    );
    let claim = format!("- The copy differs from production: {SCOPE}");
    assert!(
        read("chaos/READINESS.md")
            .lines()
            .any(|found| found == claim)
    );
}

fn refusal<T>(result: Result<T, super::Verdict>) -> String {
    match result {
        Ok(_) => panic!("the check passed"),
        Err(verdict) => {
            assert_eq!(verdict.code(), INVALID, "{verdict:?}");
            verdict.detail().to_string()
        }
    }
}

#[test]
fn a_quoted_value_is_one_line_of_ascii_json_cut_at_200_characters() {
    assert_eq!(
        quoted(&value(r#"{"a": [1, null, "\u00e9\n"]}"#)),
        r#"{"a": [1, null, "\u00e9\n"]}"#
    );
    assert_eq!(quoted(&value("NaN")), "NaN");
    let long = Value::String(Text::from("x".repeat(300)));
    assert_eq!(quoted(&long), format!("\"{}", "x".repeat(199)));
}

#[test]
fn names_are_a_list_of_at_least_one_string_each_once() {
    let listed = names(&value(r#"["b", "a"]"#)).expect("two names");
    assert_eq!(listed, [Text::from("b"), Text::from("a")]);
    for other in [
        "[]",
        r#"["a", "a"]"#,
        r#"["a", 1]"#,
        r#""a""#,
        "null",
        r#"{"a": 1}"#,
    ] {
        assert_eq!(names(&value(other)), None, "{other}");
    }
}

#[test]
fn an_integer_above_the_width_of_a_count_is_refused_with_the_keys_that_lead_to_it() {
    let most = u64::MAX;
    let fits =
        format!(r#"{{"a": {most}, "b": [-18446744073709551616, 1e30], "c": {{"d": {most}}}}}"#);
    assert_eq!(bounded(&object(&fits)), Ok(()));
    let wide =
        r#"{"a": 1, "b": {"c": [2, {"d": 18446744073709551616}], "e": 18446744073709551617}}"#;
    assert_eq!(
        refusal(bounded(&object(wide))),
        "the status.b.c.d records 18446744073709551616, above 2^64 - 1, the width of the sweep's counts"
    );
    let deep = format!(
        r#"{{"{}": {{"k": 18446744073709551616}}}}"#,
        "n".repeat(300)
    );
    let place = format!("the status.{}", "n".repeat(189));
    let detail = refusal(bounded(&object(&deep)));
    assert!(
        detail.starts_with(&format!("{place} records 1844")),
        "{detail}"
    );
}

const TOTALS: &str = r#"{"controls": {"missed": 0}, "histories": {"missed": 0}}"#;

fn missed(status: &str, entries: &str, lines: &str) -> Result<(), super::Verdict> {
    let status =
        super::super::super::core::evidence_support::merged(&object(TOTALS), &object(status));
    let lines: Vec<Value> = lines.lines().map(value).collect();
    missed_runs(&status, &object(entries), &lines)
}

#[test]
fn a_missed_run_in_any_record_beside_a_status_without_alarm_is_refused() {
    let clean = r#"{"a": {"missed": 0, "suspect_keys": {"violation: x": 1, "other": 2}}, "b": {"missed": 0}}"#;
    let line = r#"{"key": "other", "profile": "a", "class": "violation", "run": 1, "seed": 2}"#;
    assert_eq!(missed("{}", clean, line), Ok(()));
    let told = |status: &str, entries: &str, lines: &str| refusal(missed(status, entries, lines));
    let tail = ", so the totals disagree with their records";
    let entries = r#"{"a\u00e9": {"missed": 2, "suspect_keys": {"control passed: k": 1, "control met no check": 1}},
        "b": {"missed": 0, "suspect_keys": ["control passed"]}}"#;
    let lines = "{\"key\": \"other\", \"profile\": \"b\", \"class\": \"control passed\", \"run\": 1, \"seed\": 2}\n\
                 {\"key\": \"k\", \"profile\": \"b\", \"class\": \"limit\", \"run\": 1, \"seed\": 2}";
    let totals = r#"{"controls": {"missed": 3}, "histories": {"missed": 4}}"#;
    let expected = "missed runs without alarm: \"a\\u00e9\" 2, controls 3, histories 4, \"a\\u00e9\" \"control passed: k\", \
                    \"a\\u00e9\" \"control met no check\", \"b\" \"control passed\"";
    assert_eq!(told(totals, entries, lines), format!("{expected}{tail}"));
    assert_eq!(
        told("{}", r#"{"a": {"missed": "1"}}"#, ""),
        "profile \"a\" records missed as '1', which is no count"
    );
    assert_eq!(
        told(r#"{"histories": null}"#, "{}", ""),
        "the status's histories records missed as None, which is no count"
    );
    let many: Vec<String> = (0..40)
        .map(|at| format!(r#""profile-{at:02}": {{"missed": 7}}"#))
        .collect();
    let detail = told("{}", &format!("{{{}}}", many.join(", ")), "");
    let listed = detail
        .strip_prefix("missed runs without alarm: ")
        .and_then(|rest| rest.strip_suffix(tail));
    assert_eq!(listed.map(str::len), Some(300), "{detail}");
}

const ENTRIES: &str = r#"{"cluster-swarm": {"control": false, "runs": 100, "pass": 90, "caught": 0},
    "h-one": {"control": false, "runs": 64, "pass": 0, "caught": 0},
    "h-two": {"control": false, "runs": 63, "pass": 0, "caught": 0},
    "c-one": {"control": true, "runs": 70, "pass": 0, "caught": 0}}"#;

fn keys(status: &str, code: u8) -> Result<(super::Unreached, Vec<Text>), super::Verdict> {
    reach_entries(&object(status), &object(ENTRIES), code)
}

#[test]
fn the_reach_keys_have_their_form_stand_beside_exit_1_and_name_entries_outside_the_controls() {
    let both = r#"{"no_pass": ["h-one"], "unreached": {"cluster-swarm": ["hits", "faults"]}}"#;
    let (unreached, no_pass) = keys(both, 1).expect("both keys");
    let events = vec![Text::from("hits"), Text::from("faults")];
    assert_eq!(unreached, [(Text::from("cluster-swarm"), events)]);
    assert_eq!(no_pass, [Text::from("h-one")]);
    let told = |status: &str, code: u8| refusal(keys(status, code));
    for form in [
        "{}",
        "[]",
        "null",
        r#"{"cluster-swarm": []}"#,
        r#"{"cluster-swarm": ["hits", "hits"]}"#,
    ] {
        let head = "the status's unreached is no map from a profile to distinct events: ";
        let status = format!(r#"{{"no_pass": ["h-one"], "unreached": {form}}}"#);
        assert_eq!(told(&status, 1), format!("{head}{form}"));
    }
    for form in ["[]", r#"["h-one", "h-one"]"#, "[1]", r#""h-one""#] {
        let head = "the status's no_pass is no list of distinct profiles: ";
        assert_eq!(
            told(&format!(r#"{{"no_pass": {form}}}"#), 1),
            format!("{head}{form}")
        );
    }
    assert_eq!(
        told(both, 0),
        "the status carries no_pass, unreached and campaign sweep exited 0, so the exit disagrees with the \
         totals"
    );
    let tail = ", and it is no profile of the root outside the controls";
    for (status, listed) in [
        (
            r#"{"no_pass": ["h-one", "c-one"]}"#,
            "\"c-one\" under no_pass",
        ),
        (
            r#"{"no_pass": ["h-one"], "unreached": {"nowhere": ["hits"]}}"#,
            "\"nowhere\" under unreached",
        ),
    ] {
        assert_eq!(told(status, 1), format!("the status lists {listed}{tail}"));
    }
}

#[test]
fn no_pass_lists_exactly_the_profiles_at_the_floor_of_runs_with_no_pass_and_no_catch() {
    let told = |status: &str, code: u8| refusal(keys(status, code));
    assert_eq!(
        told("{}", 0),
        "\"h-one\" has 64 runs and none counted under pass or caught, and the status lists no no_pass entry \
         for it"
    );
    assert_eq!(
        told(r#"{"no_pass": ["h-one", "h-two"]}"#, 1),
        "the status lists \"h-two\" under no_pass, and it counts 63 runs, 0 passes and 0 caught runs"
    );
    assert_eq!(
        told(r#"{"no_pass": ["cluster-swarm", "h-one"]}"#, 1),
        "the status lists \"cluster-swarm\" under no_pass, and it counts 100 runs, 90 passes and 0 caught \
         runs"
    );
    let caught = r#"{"h-one": {"control": false, "runs": 64, "pass": 0, "caught": 1}}"#;
    assert!(reach_entries(&object("{}"), &object(caught), 0).is_ok());
    let uncounted = r#"{"h-one": {"control": false, "runs": 64, "pass": 0}}"#;
    assert_eq!(
        refusal(reach_entries(&object("{}"), &object(uncounted), 0)),
        "profile \"h-one\" records caught as None, which is no count"
    );
}

#[test]
fn unreached_names_rows_of_the_table_and_coverage_counters() {
    let told = |status: &str| refusal(keys(status, 1));
    assert_eq!(
        told(r#"{"no_pass": ["h-one"], "unreached": {"h-two": ["hits"]}}"#),
        "the status lists \"h-two\" under unreached, and the committed required-event table has no row for it"
    );
    assert_eq!(
        told(
            r#"{"no_pass": ["h-one"], "unreached": {"cluster-swarm": ["hits", "hit", "\u00e9"]}}"#
        ),
        "the status lists \"cluster-swarm\": [\"hit\", \"\\u00e9\"] under unreached, and they are no coverage \
         counters"
    );
    assert_eq!(REACH_KEYS, ["no_pass", "unreached"]);
}

fn sound_on(record: &str, status: &str, suspects: &str) -> Result<super::Sweep, super::Verdict> {
    let (_run, mut evidence) = sweep(record, status, suspects);
    sound(&scenario(), &mut evidence)
}

fn unsound(record: &str, status: &str, suspects: &str) -> String {
    refusal(sound_on(record, status, suspects).map(|_| ()))
}

#[test]
fn a_sound_sweep_gives_its_whole_status_its_exit_and_its_reach_keys() {
    let live = sound_on("{}", "{}", "").expect("a sound sweep");
    assert_eq!(
        (live.code, live.unreached.len(), live.no_pass.len()),
        (0, 0, 0)
    );
    let control = sound_on(CONTROL.0, CONTROL.1, "").expect("a sound sweep with a reach verdict");
    assert_eq!(control.code, 1);
    assert!(control.status.get("unreached").is_some());
    let events = [Text::from("invalidated")];
    assert_eq!(control.unreached_of("cluster-pressure"), Some(&events[..]));
    assert_eq!(control.unreached_of("cluster-swarm"), None);
}

#[test]
fn the_core_s_rules_run_with_the_reach_keys_set_aside_and_a_label_as_a_live_run() {
    assert_eq!(
        unsound(r#"{"sweep_exit": 1}"#, "{}", ""),
        "campaign sweep exited 1 and its totals carry none of alarm, no_pass, unreached"
    );
    let swept = r#"{"mode": "control", "defect": "cluster-pressure"}"#;
    assert!(sound_on(swept, "{}", "").is_ok());
    let unreplayed = r#"{"profiles": {"cluster-pressure": {"replays": 0}}}"#;
    assert_eq!(
        unsound(swept, unreplayed, ""),
        "the control cluster-pressure has 100 runs, 0 replays and 0 missed; a valid control run has runs, a \
         replay and no miss"
    );
    let (_run, mut evidence) = sweep(r#"{"sweep_exit": 3}"#, "{}", "");
    let stopped = sound(&scenario(), &mut evidence)
        .err()
        .expect("no complete sweep");
    let expected = "campaign sweep exited 3, so the root's records are no complete sweep";
    assert_eq!(told(&stopped), (INCOMPLETE, expected.to_owned()));
}

#[test]
fn an_alarm_a_wide_integer_and_an_entry_that_is_no_object_are_refused() {
    assert_eq!(
        unsound("{}", r#"{"alarm": false}"#, ""),
        "the totals carry alarm false, the sweep's mark of a missed control or history run"
    );
    assert_eq!(
        unsound("{}", r#"{"profiles": {"odd\"": 5}}"#, ""),
        "the status's entry for \"odd\\\"\" is no object"
    );
    assert_eq!(
        unsound(
            "{}",
            r#"{"profiles": {"cluster-swarm": {"turns": 18446744073709551616}}}"#,
            ""
        ),
        "the status.profiles.cluster-swarm.turns records 18446744073709551616, above 2^64 - 1, the width of \
         the sweep's counts"
    );
    assert_eq!(
        unsound(
            "{}",
            r#"{"profiles": {"cluster-swarm": {"missed": 1}}}"#,
            ""
        ),
        "missed runs without alarm: \"cluster-swarm\" 1, so the totals disagree with their records"
    );
}

#[test]
fn each_profile_of_the_scenario_is_swept_outside_the_controls_with_runs_and_a_replay() {
    let control = r#"{"profiles": {"cluster-broad": {"control": true}},
        "controls": {"profiles": 1, "runs": 100}}"#;
    assert_eq!(
        unsound("{}", control, ""),
        "the status holds no entry outside the controls for the scenario's profile cluster-broad"
    );
    assert_eq!(
        unsound(
            "{}",
            r#"{"profiles": {"cluster-broad": {"replays": 0}}}"#,
            ""
        ),
        "cluster-broad has 100 runs and 0 replays; a sound sweep ran each profile and replayed a run of it in \
         a fresh process"
    );
}

#[test]
fn a_scenario_profile_s_suspects_are_of_class_violation_by_key_and_by_listed_line() {
    let lines = Run::new("r-one");
    let head = "cluster-broad has a suspect of another class than violation: ";
    let keyed = r#"{"profiles": {"cluster-broad": {"suspects": 3,
        "suspect_keys": {"limit: wall": 1, "abort: x": 1, "other": 1}}}}"#;
    let listed = lines.suspect("cluster-broad", "other", "aaa", 3);
    assert_eq!(unsound("{}", keyed, &listed), format!("{head}\"abort: x\""));
    let other = r#"{"profiles": {"cluster-broad": {"suspects": 2, "suspect_keys": {"other": 2}}}}"#;
    let two = format!(
        "{}{}",
        lines.suspect("cluster-broad", "other", "violation", 3),
        lines.suspect("cluster-broad", "other", "limit", 4)
    );
    assert_eq!(unsound("{}", other, &two), format!("{head}\"limit\""));
    let violations = format!(
        "{}{}",
        lines.suspect("cluster-broad", "other", "violation", 3),
        lines.suspect("cluster-broad", "other", "violation", 4)
    );
    assert!(sound_on("{}", other, &violations).is_ok());
    let one = r#"{"profiles": {"cluster-broad": {"suspects": 1, "suspect_keys": {"other": 1}}}}"#;
    assert_eq!(
        unsound("{}", one, &violations),
        "suspects.jsonl lists 2 suspects of cluster-broad under 'other', and the status counts 1"
    );
}

#[test]
fn the_reach_counts_read_an_absent_counter_as_zero_and_name_the_excused_pairs_reached() {
    let status = object(
        r#"{"profiles": {"cluster-pressure": {"reached": {"hits": {"runs": 7}, "cancelled": {"runs": 2}}},
            "cluster-swarm": {"reached": {"invalidated": {"runs": 9}}},
            "odd": {"reached": {"nope": {"runs": 1}}}, "none": {}, "bad": {"reached": {"hits": {"runs": "x"}}}}}"#,
    );
    let of = |profiles: &[&str]| {
        let profiles: Vec<String> = profiles.iter().map(|name| (*name).to_owned()).collect();
        reach_counts(&status, &profiles)
    };
    let counts = of(&["cluster-pressure", "cluster-swarm"]).expect("two maps of counters");
    assert_eq!(counts[0].1, [0, 7, 0, 0, 0, 2, 0, 0, 0, 0]);
    assert_eq!(counts[1].1, [0, 0, 0, 0, 9, 0, 0, 0, 0, 0]);
    assert_eq!(
        excused_reached(&counts),
        "excused pairs reached: cluster-pressure: cancelled by 2 covered passes"
    );
    let both = vec![("cluster-pressure".to_owned(), [1; COVERAGE.len()])];
    assert_eq!(
        excused_reached(&both),
        "excused pairs reached: cluster-pressure: invalidated by 1 covered passes, cluster-pressure: \
         cancelled by 1 covered passes"
    );
    assert_eq!(excused_reached(&Vec::new()), "excused pairs reached: none");
    assert_eq!(
        refusal(of(&["odd"])),
        "profile odd records no reached map of coverage counters: {\"nope\": {\"runs\": 1}}"
    );
    assert_eq!(
        refusal(of(&["none"])),
        "profile none records no reached map of coverage counters: null"
    );
    assert_eq!(
        refusal(of(&["bad"])),
        "bad's reached.hits records runs as 'x', which is no count"
    );
}
