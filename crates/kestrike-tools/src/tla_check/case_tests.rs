use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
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
    self, Raised, Row, SCRIPT, case_of, fields, member, named, object_of, replay, text_of, top,
    unescaped, value, values,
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

/// `covers_each_case` asserts that the rows of `function` name each case of [`cases`] once and in
/// order, and that each later row holds a name and an object of replaced fields, each such row once.
fn covers_each_case(rows: &[Row], function: &str) {
    let arguments = arguments_of(rows, function);
    let declared = cases();
    let (plain, made) = arguments.split_at(declared.len().min(arguments.len()));
    let names: Vec<&str> = plain.iter().map(|named| one(function, named)).collect();
    let expected: Vec<&str> = declared.iter().map(|case| case.name.as_str()).collect();
    assert_eq!(names, expected, "{function}: the rows name the cases");
    let lines: BTreeSet<String> = made
        .iter()
        .map(|made| json::line(&Value::Array(made.to_vec())))
        .collect();
    assert_eq!(
        lines.len(),
        made.len(),
        "{function}: a made case stands twice"
    );
    for made in made {
        assert!(
            matches!(made, [Value::String(_), Value::Object(_)]),
            "{function}: {} is no made case",
            json::line(&Value::Array(made.to_vec()))
        );
    }
}

fn first_difference(case: &Case, held: &Object) -> Option<String> {
    let made = fields(case);
    if made.len() != held.len() {
        return Some(format!("the row holds {} fields", held.len()));
    }
    made.iter()
        .zip(held.iter())
        .find(|(field, recorded)| field != recorded)
        .map(|(field, _)| field.0.to_string())
}

#[test]
fn every_row_names_one_of_the_recorded_functions_and_constants() {
    let functions: BTreeSet<String> = recorded().into_iter().map(|row| row.function).collect();
    let expected = [
        "Case",
        "DEVICE_ACTIONS",
        "DEVICE_PARTS",
        "ENDING_ACTIONS",
        "EXIT_STATUS",
        "IDENTITY_ACTIONS",
        "PROFILES",
        "PUT_ACTIONS",
        "READ_ACTIONS",
        "RECOVERY_ACTIONS",
        "cases",
        "completes",
        "exit_status",
        "killing",
        "violation",
    ];
    assert_eq!(functions, expected.into_iter().map(str::to_owned).collect());
}

#[test]
fn the_cases_equal_the_recorded_rows_field_by_field_and_in_order() {
    let families = [
        lifecycle::cases().len(),
        identity::cases().len(),
        recovery::cases().len(),
        device::cases().len(),
    ];
    assert_eq!(families, [47, 52, 43, 20]);
    let declared = cases();
    let rows: Vec<Row> = recorded()
        .into_iter()
        .filter(|row| row.function == "cases")
        .collect();
    assert_eq!((declared.len(), rows.len()), (162, 162));
    for (index, (case, row)) in declared.iter().zip(&rows).enumerate() {
        assert_eq!(
            row.arguments,
            [Value::Integer(Integer::from(index))],
            "row {index} names its index"
        );
        let Ok(Value::Object(held)) = &row.result else {
            panic!("row {index} returns no object: {:?}", row.result);
        };
        let made = fields(case);
        let Some(Value::Object(settings)) = made.get("settings") else {
            panic!("{}: the fields hold no settings", case.name);
        };
        assert_eq!(
            settings.len(),
            case.settings.len(),
            "{}: a setting's name stands twice",
            case.name
        );
        assert_eq!(
            first_difference(case, held),
            None,
            "{}: the first field that differs",
            case.name
        );
    }
}

#[test]
fn the_field_comparison_names_the_first_field_that_differs() {
    let case = &cases()[0];
    let held = fields(case);
    assert_eq!(first_difference(case, &held), None);
    let mut changed = case.clone();
    changed.module.push('x');
    changed.expected.push('x');
    assert_eq!(first_difference(&changed, &held), Some("module".to_owned()));
}

#[test]
fn exit_status_gives_each_recorded_status() {
    let rows = recorded();
    let count = replay(&rows, "exit_status", as_recorded, |arguments| {
        exit_status(one("exit_status", arguments)).map(integer)
    });
    assert_eq!(count, 126);
    let mut outcomes: Vec<&str> = Vec::new();
    let declared = cases();
    for case in &declared {
        if !outcomes.contains(&case.expected.as_str()) {
            outcomes.push(&case.expected);
        }
    }
    let read: Vec<&str> = arguments_of(&rows, "exit_status")
        .into_iter()
        .map(|arguments| one("exit_status", arguments))
        .collect();
    let (declared_outcomes, made) = read.split_at(outcomes.len());
    assert_eq!(declared_outcomes, outcomes);
    let distinct: BTreeSet<&str> = made.iter().copied().collect();
    assert_eq!(distinct.len(), made.len(), "a made outcome stands twice");
    for (prefix, _) in EXIT_STATUS {
        assert!(distinct.contains(prefix), "no row records {prefix:?}");
    }
    assert!(distinct.contains(""), "no row records the empty text");
}

#[test]
fn completes_gives_each_recorded_answer() {
    let rows = recorded();
    let count = replay(&rows, "completes", as_recorded, |arguments| {
        completes(&named(arguments)).map(Value::Bool)
    });
    assert_eq!(count, 185);
    covers_each_case(&rows, "completes");
}

const UNASSIGNED: [char; 2] = ['\u{378}', '\u{870}'];

/// Python's `repr` writes each code point of [`UNASSIGNED`], which Unicode 13.0 leaves unassigned, as a
/// `\u` escape, and [`Text::repr`] writes the code point itself. A refusal of `Case::checked` and of
/// `killing` opens with the case's name as it stands, then holds fixed words and at most one `repr`;
/// `as_written` keeps the name and turns each such escape behind it back into the code point.
fn as_written(row: &Row) -> Result<Value, Raised> {
    let opening = format!("{}: ", named(&row.arguments).name);
    row.result.clone().map_err(|raised| Raised {
        sentence: raised.sentence.map(|sentence| {
            let rest = sentence
                .strip_prefix(&opening)
                .unwrap_or_else(|| panic!("the sentence {sentence:?} opens with no {opening:?}"));
            format!("{opening}{}", unescaped(rest, &UNASSIGNED))
        }),
        ..raised
    })
}

fn value_error(sentence: &str) -> Result<Value, Raised> {
    Err(Raised {
        class: "ValueError".to_owned(),
        sentence: Some(sentence.to_owned()),
    })
}

fn refusal_row(function: &str, case: &str, replaced: &[(&str, Value)], sentence: &str) -> Row {
    let mut fields = Object::new();
    for &(field, ref held) in replaced {
        fields.insert(field, held.clone());
    }
    Row {
        function: function.to_owned(),
        arguments: vec![value(case), Value::Object(fields)],
        result: value_error(sentence),
    }
}

#[test]
fn as_written_turns_the_escape_of_the_code_point_and_keeps_an_escaped_backslash() {
    let killed = refusal_row(
        "killing",
        "admit-over-share",
        &[("expected", value("A\u{378}\\u0378"))],
        r"admit-over-share: the kill rules read no violated property in the outcome 'A\u0378\\u0378'",
    );
    assert_eq!(
        as_written(&killed),
        value_error(&format!(
            "admit-over-share: the kill rules read no violated property in the outcome 'A\u{378}{}'",
            r"\\u0378"
        ))
    );
    let built = refusal_row(
        "Case",
        "successor-keeps-label",
        &[("coverage", values(&["Serve\u{378}", "\u{870}\\u0870"]))],
        r"successor-keeps-label: coverage ('Serve\u0378', '\u0870\\u0870') is not a tuple of action names",
    );
    assert_eq!(
        as_written(&built),
        value_error(&format!(
            "successor-keeps-label: coverage ('Serve\u{378}', '\u{870}{}') is not a tuple of action names",
            r"\\u0870"
        ))
    );
}

/// The first made case's name holds U+0378 and the six characters `\u0378`, and its `coverage` holds
/// U+0378: the recorded sentence writes the name as it stands and escapes the code point in the tuple.
/// The second refusal holds no `repr` and stays whole.
#[test]
fn as_written_keeps_a_case_s_name_as_it_stands() {
    let literal = r"\u0378";
    let row = refusal_row(
        "Case",
        "successor-keeps-label",
        &[
            ("name", value(&format!("\u{378}{literal}"))),
            ("coverage", values(&["Serve\u{378}"])),
        ],
        &format!("\u{378}{literal}: coverage ('Serve{literal}',) is not a tuple of action names"),
    );
    assert_eq!(
        as_written(&row),
        value_error(&format!(
            "\u{378}{literal}: coverage ('Serve\u{378}',) is not a tuple of action names"
        ))
    );
    let lasso = refusal_row(
        "Case",
        "successor-keeps-label",
        &[("name", value(literal)), ("liveness", Value::Bool(true))],
        &format!("{literal}: ends names a last step, and a temporal counterexample is a lasso"),
    );
    assert_eq!(as_written(&lasso), lasso.result);
    let count = replay(&[row, lasso], "Case", as_written, |arguments| {
        named(arguments)
            .checked()
            .map(|case| Value::Object(fields(&case)))
    });
    assert_eq!(count, 2);
}

#[test]
#[should_panic(expected = "opens with no \"successor-keeps-label: \"")]
fn as_written_refuses_a_sentence_that_opens_with_another_name() {
    let _ = as_written(&refusal_row(
        "Case",
        "successor-keeps-label",
        &[("coverage", values(&["Serve\u{378}"]))],
        r"put: coverage ('Serve\u0378',) is not a tuple of action names",
    ));
}

#[test]
fn killing_gives_each_recorded_property_or_sentence() {
    let rows = recorded();
    let count = replay(&rows, "killing", as_written, |arguments| {
        killing(&named(arguments)).map(|found| found.map_or(Value::Null, |name| value(&name)))
    });
    assert_eq!(count, 185);
    covers_each_case(&rows, "killing");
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
        (32, 45, 62, 4)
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
fn the_reader_reads_the_recorded_document_at_the_checkout_s_top() {
    let rows = recorded_support::read(NAME, DOCUMENT, &top())
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(rows.len(), 685);
}

#[test]
fn the_reader_refuses_the_document_with_one_digit_of_its_blob_changed() {
    let blob = recorded_blob();
    let first = if blob.starts_with('0') { '1' } else { '0' };
    let changed = format!("{first}{}", &blob[1..]);
    let text = DOCUMENT.replacen(
        &format!("\"blob\": \"{blob}\""),
        &format!("\"blob\": \"{changed}\""),
        1,
    );
    assert_ne!(text, DOCUMENT);
    let refused = refusal(&text, &top());
    assert!(
        refused.ends_with(&format!(
            "{SCRIPT} was recorded as {changed}, and the tree holds {blob}"
        )),
        "{refused}"
    );
}

#[test]
fn the_reader_refuses_a_top_whose_script_is_edited() {
    let (scratch, bytes) = scratch_top("tla-check-edited", b"\n");
    let found = blob_id::<sha1::Sha1>(&bytes);
    let refused = refusal(DOCUMENT, &scratch.0);
    assert!(
        refused.ends_with(&format!(
            "{SCRIPT} was recorded as {}, and the tree holds {found}",
            recorded_blob()
        )),
        "{refused}"
    );
}

#[test]
fn the_reader_refuses_a_top_that_lacks_the_script() {
    let scratch = Scratch::new("tla-check-absent");
    let refused = refusal(DOCUMENT, &scratch.0);
    assert!(
        refused.contains(&format!(
            "{SCRIPT} was recorded as {}, and its read fails: ",
            recorded_blob()
        )),
        "{refused}"
    );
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
    let wrong = "0".repeat(40);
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
        (inputs(&format!("\"{declared}\": \"{wrong}\"")), format!("{declared} was recorded as {wrong}, and the tree holds {declared_id}")),
        (inputs(&format!("\"tla/absent.json\": \"{wrong}\"")), format!("tla/absent.json was recorded as {wrong}, and its read fails: ")),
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
fn the_reader_reads_a_scratch_top_that_holds_the_script_s_recorded_bytes() {
    let (scratch, _) = scratch_top("tla-check-copy", b"");
    let rows = recorded_support::read(NAME, DOCUMENT, &scratch.0)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(rows.len(), 685);
}

fn scratch_top(label: &str, suffix: &[u8]) -> (Scratch, Vec<u8>) {
    let scratch = Scratch::new(label);
    DirBuilder::new()
        .mode(0o700)
        .create(scratch.0.join("tla"))
        .expect("the scratch tla directory is made");
    let mut bytes = fs::read(top().join(SCRIPT)).expect("the script reads");
    bytes.extend_from_slice(suffix);
    let mut copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(scratch.0.join(SCRIPT))
        .expect("the copy is made");
    copy.write_all(&bytes).expect("the copy is written");
    (scratch, bytes)
}

#[test]
fn checked_gives_each_recorded_case_or_sentence() {
    let rows = recorded();
    let count = replay(&rows, "Case", as_written, |arguments| {
        named(arguments)
            .checked()
            .map(|case| Value::Object(fields(&case)))
    });
    assert_eq!(count, 17);
    let turned: Vec<&[Value]> = rows
        .iter()
        .filter(|row| row.function == "Case" && as_written(row) != row.result)
        .map(|row| row.arguments.as_slice())
        .collect();
    let coverage = |name: &str| {
        let mut replaced = Object::new();
        replaced.insert("coverage", values(&[name]));
        [value("successor-keeps-label"), Value::Object(replaced)]
    };
    assert_eq!(
        turned,
        [coverage("Serve\u{378}"), coverage("Serve\u{870}")],
        "the rows of Case whose recorded sentence holds an escape the replay turns"
    );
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
    let successor: Vec<&str> = registered
        .iter()
        .filter(|case| case.mutation.is_some() && case.invariant.as_deref() == Some("XBeforeV"))
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(successor, ["successor-before-exclusion"]);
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
