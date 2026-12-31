use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{
    Case, EXIT_STATUS, PROFILES, Settings, cases, completes, exit_status, killing, violation,
};
use crate::classes;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;
use crate::tla_check::Error;
use crate::tla_check::recorded_support::{
    self, Raised, Row, SCRIPT, assert_refused, case_of, fields, member, object_of, replay, text_of,
    top, value, values,
};
use crate::tla_check::{device, identity, lifecycle, recovery};

const NAME: &str = "case_recorded.json";
const DOCUMENT: &str = include_str!("case_recorded.json");

fn recorded() -> Vec<Row> {
    recorded_support::rows(NAME, DOCUMENT)
}

fn integer(value: u8) -> Value {
    Value::Integer(Integer::from(u64::from(value)))
}

fn as_recorded(row: &Row) -> Result<Value, Raised> {
    row.result.clone()
}

fn one<'a>(function: &str, arguments: &'a [Value]) -> &'a str {
    match arguments {
        [text] => text_of(text),
        other => panic!(
            "{function} takes one text, not {}",
            json::line(&Value::Array(other.to_vec()))
        ),
    }
}

fn arguments_of<'r>(rows: &'r [Row], function: &str) -> Vec<&'r [Value]> {
    rows.iter()
        .filter(|row| row.function == function)
        .map(|row| row.arguments.as_slice())
        .collect()
}

#[test]
fn every_row_names_one_of_the_recorded_functions_and_constants() {
    let functions: BTreeSet<String> = recorded().into_iter().map(|row| row.function).collect();
    let expected = [
        "DEVICE_ACTIONS",
        "DEVICE_PARTS",
        "ENDING_ACTIONS",
        "EXIT_STATUS",
        "IDENTITY_ACTIONS",
        "PROFILES",
        "PUT_ACTIONS",
        "READ_ACTIONS",
        "RECOVERY_ACTIONS",
        "exit_status",
        "violation",
    ];
    assert_eq!(functions, expected.into_iter().map(str::to_owned).collect());
}

#[test]
fn exit_status_gives_each_recorded_status() {
    let rows = recorded();
    let count = replay(&rows, "exit_status", as_recorded, |arguments| {
        exit_status(one("exit_status", arguments)).map(integer)
    });
    assert_eq!(count, 126);
    let made: Vec<&str> = arguments_of(&rows, "exit_status")
        .into_iter()
        .map(|args| one("exit_status", args))
        .collect();
    let distinct: BTreeSet<&str> = made.iter().copied().collect();
    assert_eq!(distinct.len(), made.len(), "a made outcome stands twice");
    for (prefix, _) in EXIT_STATUS {
        assert!(distinct.contains(prefix), "no row records {prefix:?}");
    }
    assert!(distinct.contains(""), "no row records the empty text");
}

#[test]
fn violation_gives_the_recorded_outcome() {
    let rows = recorded();
    let count = replay(&rows, "violation", as_recorded, |arguments| {
        Ok(value(&violation(one("violation", arguments))))
    });
    assert_eq!(count, 1);
    assert_eq!(arguments_of(&rows, "violation"), [[value("TypeOK")]]);
}

fn made_row(argument: &str, result: Result<Value, Raised>) -> Row {
    Row {
        function: "exit_status".to_owned(),
        arguments: vec![value(argument)],
        result,
    }
}

fn replay_status(row: Row) {
    replay(&[row], "exit_status", as_recorded, |arguments| {
        exit_status(one("exit_status", arguments)).map(integer)
    });
}

#[test]
fn replay_reads_a_row_whose_result_is_the_call_s() {
    replay_status(made_row("Error: Deadlock reached.", Ok(integer(11))));
}

#[test]
#[should_panic(expected = "exit_status of [\"Error: Deadlock reached.\"] differs from its row")]
fn replay_fails_on_a_row_whose_returned_value_differs() {
    replay_status(made_row("Error: Deadlock reached.", Ok(integer(12))));
}

#[test]
#[should_panic(expected = "exit_status of [\"bogus\"] differs from its row")]
fn replay_fails_on_a_row_whose_raised_class_differs() {
    replay_status(made_row(
        "bogus",
        Err(Raised {
            class: "ValueError".to_owned(),
            sentence: None,
        }),
    ));
}

#[test]
fn each_error_kind_displays_its_text_and_holds_its_source() {
    let Err(Error::NoStatus(outcome)) = exit_status("bogus") else {
        panic!("bogus opens with an exit status");
    };
    assert_eq!(outcome, "bogus");
    let missing = io::Error::from_raw_os_error(2);
    let os_text = format!("tla/absent: {missing}");
    for (error, text) in [
        (
            Error::NoStatus(outcome),
            "no exit status opens the outcome 'bogus'",
        ),
        (Error::Refused(Text::from("refused")), "refused"),
        (Error::Type(Text::from("typed")), "typed"),
        (Error::Pattern(Text::from("pattern")), "pattern"),
        (
            Error::Os {
                path: PathBuf::from("tla/absent"),
                error: missing,
            },
            os_text.as_str(),
        ),
    ] {
        assert_eq!(error.to_string(), text);
        assert!(std::error::Error::source(&error).is_none(), "{text}");
    }
}

/// The tables of `text` whose last column is `Last step`, each with its rows: the case in the first cell and the
/// actions in the last, each between back quotes.
fn last_steps(text: &str) -> Vec<Vec<(String, Vec<String>)>> {
    let quoted = |cell: &str| -> Vec<String> {
        let words = cell.split('`').skip(1).step_by(2);
        words.map(str::to_owned).collect()
    };
    let mut tables = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        match cells.as_slice() {
            [.., "Last step"] => {
                inside = true;
                tables.push(Vec::new());
            }
            [first, .., last] if inside && !first.starts_with('-') => {
                let row = (quoted(first).concat(), quoted(last));
                tables
                    .last_mut()
                    .expect("the table that holds the row")
                    .push(row);
            }
            [_, ..] if line.starts_with('|') => {}
            _ => inside = false,
        }
    }
    tables
}

/// Each row of the models' page that gives a mutation case its counterexample's last step names the actions that the
/// case declares, and no action where the case declares none.
#[test]
fn the_page_s_last_steps_are_the_actions_that_the_cases_declare() {
    let declared = cases();
    let tables = last_steps(include_str!("../../../../tla/README.md"));
    let [failover, recovery] = &tables[..] else {
        panic!("the page holds two tables of last steps: {tables:?}");
    };
    let rows = [failover.len(), recovery.len()];
    assert!(
        !rows.contains(&0) && rows.iter().sum::<usize>() > 20,
        "{tables:?}"
    );
    for (name, steps) in tables.into_iter().flatten() {
        let case = declared.iter().find(|case| case.name == name);
        let case = case.unwrap_or_else(|| panic!("the page names no case: {name}"));
        assert_eq!(steps, case.ends, "{name}");
    }
    let table = "| Case | Violates | Last step |\n|---|---|---|\n| `a` | `P` | `B` or `C` |\n| `d` | `P` | none |\n\n| `e` | `F` |";
    let read = [("a", vec!["B", "C"]), ("d", vec![])];
    let read = read.map(|(name, steps)| {
        let steps = steps.into_iter().map(str::to_owned).collect();
        (name.to_owned(), steps)
    });
    assert_eq!(last_steps(table), [read]);
}

#[test]
fn cases_compare_settings_in_their_order() {
    let case = cases()
        .into_iter()
        .find(|case| case.settings.len() >= 2)
        .expect("a case holds two settings");
    assert_eq!(case.clone(), case);
    let mut swapped = case.clone();
    swapped.settings.swap(0, 1);
    assert_ne!(swapped.settings[0].0, case.settings[0].0);
    assert_ne!(swapped, case);
}

#[test]
fn the_builders_fill_their_defaults() {
    let made = Case::new("made", "Made.cfg", "MadeMC", "Made.tla", &["A"]);
    assert_eq!(made.settings, Settings::new());
    assert_eq!(
        identity::identity("made", &[], None).coverage,
        identity::IDENTITY_ACTIONS
    );
    assert_eq!(
        lifecycle::lifecycle("made", &[], &["C"], Some(&["A", "B"])).coverage,
        ["A", "B", "C"]
    );
}

#[test]
fn each_table_holds_its_recorded_value() {
    let mut profiles = Object::new();
    for (name, tiers) in PROFILES {
        profiles.insert(name, values(tiers));
    }
    let statuses = EXIT_STATUS
        .iter()
        .map(|&(prefix, status)| Value::Array(vec![value(prefix), integer(status)]))
        .collect();
    let tables = [
        ("PROFILES", Value::Object(profiles)),
        ("EXIT_STATUS", Value::Array(statuses)),
        ("PUT_ACTIONS", values(lifecycle::PUT_ACTIONS)),
        ("ENDING_ACTIONS", values(lifecycle::ENDING_ACTIONS)),
        ("READ_ACTIONS", values(lifecycle::READ_ACTIONS)),
        ("IDENTITY_ACTIONS", values(identity::IDENTITY_ACTIONS)),
        ("RECOVERY_ACTIONS", values(recovery::RECOVERY_ACTIONS)),
        ("DEVICE_ACTIONS", values(device::DEVICE_ACTIONS)),
        ("DEVICE_PARTS", value(device::DEVICE_PARTS)),
    ];
    let rows = recorded();
    for (name, value) in tables {
        let count = replay(&rows, name, as_recorded, |arguments| {
            assert!(arguments.is_empty(), "{name} takes no arguments");
            Ok(value.clone())
        });
        assert_eq!(count, 1, "{name} has one row");
    }
}

#[test]
fn the_declaration_lists_every_runner_case_in_one_profile() {
    let path = top().join("verification/tlc/expected.json");
    let read =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let declaration =
        json::parse_unique(&read).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let declaration = object_of(&declaration);
    let declared = cases();
    let mut names: Vec<&str> = declared.iter().map(|case| case.name.as_str()).collect();
    names.sort_unstable();
    let mut listed: Vec<&str> = Vec::new();
    for (_, tier) in object_of(member(declaration, "profiles")).iter() {
        let Value::Array(tier) = tier else {
            panic!("a profile is no list: {}", json::line(tier));
        };
        listed.extend(tier.iter().map(text_of));
    }
    listed.sort_unstable();
    assert_eq!(names, listed);
    assert_eq!(
        names.iter().collect::<BTreeSet<_>>().len(),
        names.len(),
        "a name stands twice"
    );
    let entries = object_of(member(declaration, "cases"));
    let mut keys: Vec<&str> = entries
        .iter()
        .map(|(key, _)| key.to_str().expect("a case name is UTF-8"))
        .collect();
    keys.sort_unstable();
    assert_eq!(names, keys);
    for case in &declared {
        let entry = object_of(member(entries, &case.name));
        assert_eq!(
            text_of(member(entry, "outcome")),
            case.expected,
            "{}: the outcome differs",
            case.name
        );
        let finishes = completes(case).unwrap_or_else(|error| panic!("{}: {error}", case.name));
        assert_eq!(
            entry.get("distinct").is_some(),
            finishes,
            "{}: distinct stands where completes does not",
            case.name
        );
    }
}

#[test]
fn every_setting_invariant_and_specification_name_is_a_plain_identifier() {
    let plain = classes::compiled(r"\A[A-Za-z_][A-Za-z0-9_]*\z");
    let declared = cases();
    let settings: BTreeSet<&str> = declared
        .iter()
        .flat_map(|case| case.settings.iter().map(|(name, _)| name.as_str()))
        .collect();
    let invariants: BTreeSet<&str> = declared
        .iter()
        .filter_map(|case| case.invariant.as_deref())
        .collect();
    let specs: BTreeSet<&str> = declared.iter().map(|case| case.spec.as_str()).collect();
    let with_invariant = declared
        .iter()
        .filter(|case| case.invariant.is_some())
        .count();
    for (kind, names) in [
        ("setting", &settings),
        ("invariant", &invariants),
        ("specification", &specs),
    ] {
        for name in names {
            assert!(
                plain.is_match(name),
                "the {kind} name {name:?} is no plain identifier"
            );
        }
    }
    assert_eq!(
        (
            settings.len(),
            invariants.len(),
            with_invariant,
            specs.len()
        ),
        (58, 67, 120, 4)
    );
}

fn recorded_blob() -> String {
    let document = json::parse_unique(DOCUMENT).expect("the recorded document is JSON");
    let blob = text_of(member(
        object_of(member(object_of(&document), "recorded")),
        "blob",
    ))
    .to_owned();
    assert!(
        blob.len() == 40 && blob.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{NAME}: recorded.blob {blob:?} is no SHA-1 id"
    );
    blob
}

fn refusal(text: &str, top: &Path) -> String {
    match recorded_support::read("made.json", text, top) {
        Ok(rows) => panic!("the made document reads as {} rows", rows.len()),
        Err(refusal) => {
            assert!(
                refusal.starts_with("the recorded document made.json: "),
                "{refusal}"
            );
            refusal
        }
    }
}

#[test]
fn the_recording_reads_with_no_runner_script() {
    let scratch = Scratch::new("recorded-without-script");
    let rows = recorded_support::read(NAME, DOCUMENT, &scratch.0).expect("a historical recording");
    assert_eq!(rows.len(), 136);
    assert!(!scratch.0.join(SCRIPT).exists());
}

#[test]
fn the_reader_refuses_each_made_document_of_another_form() {
    let blob = recorded_blob();
    let declared = "verification/tlc/expected.json";
    let declared_id =
        blob_id::<sha1::Sha1>(&fs::read(top().join(declared)).expect("the declaration reads"));
    let head = |members: &str| format!("{{\"recorded\": {{{members}}}, \"rows\": []}}");
    let good = format!(
        "\"script\": \"{SCRIPT}\", \"blob\": \"{blob}\", \"inputs\": {{}}, \"python\": \"3.9.25\", \"command\": \"\""
    );
    let inputs = |members: &str| {
        head(&good.replace("\"inputs\": {}", &format!("\"inputs\": {{{members}}}")))
    };
    let made = [
        ("[]".to_owned(), "the text is no JSON object".to_owned()),
        ("{\"recorded\": {}, \"recorded\": {}}".to_owned(), "the text is no JSON: ".to_owned()),
        (format!("{{\"rows\": [], \"recorded\": {{{good}}}}}"), "its members are [\"rows\", \"recorded\"], not recorded and rows".to_owned()),
        (head(&good.replace(", \"command\": \"\"", "")), "recorded holds [\"script\", \"blob\", \"inputs\", \"python\"], not ".to_owned()),
        (head(&format!("{good}, \"host\": \"\"")), "recorded holds [\"script\", \"blob\", \"inputs\", \"python\", \"command\", \"host\"], not ".to_owned()),
        (head(&good.replace(SCRIPT, "tla/other.py")), "the script tla/other.py is not tla/check.py".to_owned()),
        (head(&good.replace("\"python\": \"3.9.25\"", "\"python\": 3")), "python is no text".to_owned()),
        (head(&good.replace("\"inputs\": {}", "\"inputs\": []")), "inputs is no object".to_owned()),
        (inputs("\"../x\": \"0\""), "the path ../x is no relative path under the top".to_owned()),
        (inputs(&format!("\"{declared}\": 0")), format!("the id of the input {declared} is no text")),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": {{}}}}"), "rows is no array".to_owned()),
        ("{\"recorded\": [], \"rows\": []}".to_owned(), "recorded is no object".to_owned()),
        (head(&good.replace(&format!("\"script\": \"{SCRIPT}\""), "\"script\": 1")), "script is no text".to_owned()),
        (head(&good.replace(&format!("\"blob\": \"{blob}\""), "\"blob\": null")), "blob is no text".to_owned()),
        (head(&good.replace("\"command\": \"\"", "\"command\": []")), "command is no text".to_owned()),
        (inputs("\"/x\": \"0\""), "the path /x is no relative path under the top".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"sentence\": \"s\", \"raised\": \"E\"}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"returned\": 1}}]}}"), "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": 1, \"arguments\": [], \"returned\": 1}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"returned\": 1, \"raised\": \"E\"}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [1]}}"), "row 0 is no row: 1".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": {{}}, \"returned\": 1}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"raised\": 1}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"raised\": 1, \"sentence\": \"s\"}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"raised\": \"E\", \"sentence\": 1}}]}}"),
         "row 0 is no row: ".to_owned()),
        (inputs("\"\\ud800\": \"0\""), "is no UTF-8".to_owned()),
    ];
    for (text, reason) in made {
        let refused = refusal(&text, &top());
        assert!(refused.contains(&reason), "{text}: {refused}");
    }
    for control in [
        head(&good),
        inputs(&format!("\"{declared}\": \"{declared_id}\"")),
    ] {
        let rows = recorded_support::read("made.json", &control, &top())
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        assert!(rows.is_empty());
    }
}

#[test]
fn each_case_rebuilds_from_its_fields() {
    for case in cases() {
        assert_eq!(case_of(&fields(&case)), case, "{}", case.name);
    }
}

#[test]
fn a_made_case_checks_coverage_liveness_and_the_mutation_outcome() {
    let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &["Act"]);
    assert_eq!(case.clone().checked().unwrap(), case);
    assert!(completes(&case).unwrap());
    assert_eq!(killing(&case).unwrap(), None);
    case.mutation = Some(("1".into(), "2".into()));
    case.expected = violation("Safe");
    assert!(!completes(&case).unwrap());
    assert_eq!(killing(&case).unwrap().as_deref(), Some("Safe"));
    case.coverage = vec!["Act with spaces".into()];
    assert_refused(
        "malformed coverage on a mutation",
        case.clone().checked(),
        "made: coverage ('Act with spaces',) is not a tuple of action names",
    );
    case.coverage = vec!["Act".into()];
    case.ends = vec!["Act".into()];
    case.liveness = true;
    assert_refused(
        "last step on a liveness check",
        case.checked(),
        "made: ends names a last step, and a temporal counterexample is a lasso",
    );
}

#[test]
fn made_ends_names_precede_coverage_and_require_a_finite_trace() {
    let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &["bad coverage"]);
    case.ends = vec!["bad end".into()];
    assert_refused(
        "both action-name lists are malformed",
        case.clone().checked(),
        "made: ends ('bad end',) is not a tuple of action names",
    );
    for (label, liveness, outcome) in [
        ("liveness flag", true, "Model checking completed."),
        (
            "singular temporal",
            false,
            "Error: Temporal property Live was violated.",
        ),
        (
            "plural temporal",
            false,
            "Error: Temporal properties were violated.",
        ),
    ] {
        case.expected = outcome.into();
        case.liveness = liveness;
        case.ends = vec!["Act".into()];
        case.coverage = vec!["bad coverage".into()];
        assert_refused(
            format!("{label}: coverage precedes the lasso check"),
            case.clone().checked(),
            "made: coverage ('bad coverage',) is not a tuple of action names",
        );
        case.coverage = vec!["Act".into()];
        assert_refused(
            label,
            case.clone().checked(),
            "made: ends names a last step, and a temporal counterexample is a lasso",
        );
        case.ends.clear();
        assert_eq!(case.clone().checked().unwrap(), case, "{label}");
    }
}

#[test]
fn made_action_name_spellings_match_the_recorded_case_shape() {
    let base = Case::new(
        "successor-keeps-label",
        "Small.cfg",
        "Small",
        "Small.tla",
        &[],
    );
    let mut admitted = base.clone();
    admitted.ends = super::owned(&["Serve", "Commit"]);
    admitted.coverage = super::owned(&["Serve²"]);
    assert_eq!(admitted.clone().checked().unwrap(), admitted);

    for (ends, coverage, liveness, diagnostic) in [
        (&["Se-rve"][..], &["Serve"][..], false, "ends ('Se-rve',)"),
        (
            &["Serve", "Com mit"],
            &["Serve"],
            false,
            "ends ('Serve', 'Com mit')",
        ),
        (&["A-B"], &["Serve"], true, "ends ('A-B',)"),
        (&["Serve"], &["Serve", ""], false, "coverage ('Serve', '')"),
        (
            &["Serve"],
            &["Serve\u{301}"],
            false,
            "coverage ('Serve\u{301}',)",
        ),
        (&["Serve"], &["Serve\n"], false, r"coverage ('Serve\n',)"),
        (
            &["Serve"],
            &["Serve\u{378}"],
            false,
            r"coverage ('Serve\u0378',)",
        ),
        (
            &["Serve"],
            &["Serve\u{870}"],
            false,
            r"coverage ('Serve\u0870',)",
        ),
    ] {
        let case = Case {
            ends: super::owned(ends),
            coverage: super::owned(coverage),
            liveness,
            ..base.clone()
        };
        let diagnostic = recorded_support::unescaped(diagnostic, &['\u{378}', '\u{870}']);
        let expected =
            format!("successor-keeps-label: {diagnostic} is not a tuple of action names");
        assert_refused(
            format!("ends {ends:?}, coverage {coverage:?}, liveness {liveness}"),
            case.checked(),
            expected,
        );
    }

    let mut mutated = Case {
        name: "admit-over-share".into(),
        mutation: Some(("TRUE".into(), "FALSE".into())),
        ..base
    };
    for kind in ["Invariant", "Action property"] {
        mutated.expected = format!("Error: {kind} Capacity² is violated.");
        assert_eq!(
            killing(&mutated).unwrap().as_deref(),
            Some("Capacity²"),
            "{kind}"
        );
    }
    mutated.expected = "xError: Invariant Capacity is violated.".into();
    assert_eq!(killing(&mutated).unwrap(), None);
    for (kind, label, tail, escaped) in [
        (
            "Invariant",
            "combining mark",
            "Capacity\u{301} is violated.",
            None,
        ),
        ("Invariant", "hyphen", "Capacity-1 is violated.", None),
        (
            "Invariant",
            "trailing line feed",
            "Capacity is violated.\n",
            Some(r"Capacity is violated.\n"),
        ),
        (
            "Invariant",
            "initial state",
            "Capacity is violated by the initial state:",
            None,
        ),
        (
            "Action property",
            "two words",
            "Capacity Two is violated.",
            None,
        ),
        ("Action property", "hyphen", "Capacity-1 is violated.", None),
        (
            "Action property",
            "missing period",
            "Capacity is violated",
            None,
        ),
        (
            "Action property",
            "trailing line feed",
            "Capacity is violated.\n",
            Some(r"Capacity is violated.\n"),
        ),
        (
            "Action property",
            "initial-state wording",
            "Capacity is violated by the initial state",
            None,
        ),
    ] {
        mutated.expected = format!("Error: {kind} {tail}");
        let written = escaped.unwrap_or(tail);
        assert_refused(
            format!("{kind}: {label}"),
            killing(&mutated),
            format!(
                "admit-over-share: the kill rules read no violated property in the outcome 'Error: {kind} {written}'"
            ),
        );
    }
}

#[test]
fn each_declared_case_passes_checked() {
    for case in cases() {
        let name = case.name.clone();
        assert_eq!(
            case.clone().checked().map_err(|error| error.to_string()),
            Ok(case),
            "{name}"
        );
    }
}

#[test]
fn the_recovery_registry_and_the_catalog_hold_what_the_guide_states() {
    let registered: Vec<Case> = cases()
        .into_iter()
        .filter(|case| case.tier == "pr")
        .collect();
    let stay_out: Vec<(&str, &Settings)> = registered
        .iter()
        .filter(|case| killing(case).unwrap().as_deref() == Some("ExcludedStayOut"))
        .map(|case| (case.name.as_str(), &case.settings))
        .collect();
    let none = Settings::new();
    assert_eq!(
        stay_out,
        [
            ("crash-clears-exclusions", &none),
            ("exclude-keeps-binding", &none)
        ]
    );
    let successor: Vec<(&str, &Settings)> = registered
        .iter()
        .filter(|case| case.mutation.is_some() && case.invariant.as_deref() == Some("XBeforeV"))
        .map(|case| (case.name.as_str(), &case.settings))
        .collect();
    let replacement = super::pairs(&[("Replacement", "TRUE")]);
    assert_eq!(
        successor,
        [
            ("successor-before-exclusion", &replacement),
            ("recover-unpublished-successor", &none)
        ]
    );
    let catalog = fs::read_to_string(top().join("verification/obligations.json")).unwrap();
    let catalog = json::parse_unique(&catalog).unwrap();
    let Value::Array(records) = member(object_of(&catalog), "records") else {
        panic!("the catalog's records are a list");
    };
    let record = |id: &str| {
        records
            .iter()
            .map(object_of)
            .find(|record| text_of(member(record, "id")) == id)
            .unwrap_or_else(|| panic!("the catalog holds {id}"))
    };
    let controls: Vec<String> = stay_out
        .iter()
        .map(|(name, _)| format!(r#"{{"test": "{name}", "violation": "ExcludedStayOut"}}"#))
        .collect();
    assert_eq!(
        json::line(member(record("exclusions-survive-the-crash"), "controls")),
        format!("[{}]", controls.join(", "))
    );
    let bound = member(
        record("recovered-binding-is-authorized-and-fresh"),
        "controls",
    );
    assert!(
        json::line(bound)
            .contains(r#"{"test": "recover-unpublished-successor", "violation": "XBeforeV"}"#)
    );
    let excluded = [
        "recovery-replacement",
        "NoVisibleSuccessor",
        "successor-before-exclusion",
    ];
    for record in records.iter().map(object_of) {
        let Value::Array(tests) = member(record, "tests") else {
            panic!("a record's tests are a list");
        };
        let Value::Array(controls) = member(record, "controls") else {
            panic!("a record's controls are a list");
        };
        let cited = tests.iter().chain(
            controls
                .iter()
                .map(|control| member(object_of(control), "test")),
        );
        for test in cited {
            assert!(!excluded.contains(&text_of(test)), "{}", json::line(test));
        }
    }
}
